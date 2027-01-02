# Decisions

Short records of choices that are not obvious from the code. Newest last.

## D-01 Rust with GPUI Kit for the UI

- **Context:** the app must start fast, stay light with 100+ project solutions and render a
  terminal smoothly. Visual Studio's weight is the reason the project exists.
- **Decision:** Rust with GPUI Kit 0.13 (GPU-rendered, the framework behind Zed), which brings
  an editor with tree-sitter highlighting, tree, menus, resizable panels and a title bar.
- **Consequences:** docs on gpui-kit.com describe 0.12, so APIs must be checked against the 0.13
  sources. Some platform behavior (title bar hit testing) needs care; see D-07.

## D-02 Own terminal view on alacritty_terminal

- **Context:** existing GPUI terminal crates target other GPUI versions.
- **Decision:** use `alacritty_terminal` for the PTY (ConPTY on Windows) and terminal state, and
  render the grid ourselves as styled text with the Campbell palette.
- **Consequences:** selection/copy and mouse reporting are ours to build. Rendering heavy
  output is a known performance issue to optimise.

## D-03 Build with one solution filter, run with `dotnet run --no-build`

- **Context:** a multi-project launch profile must build its projects once and start them all,
  like Visual Studio.
- **Decision:** write `<solution dir>/.vs/code-code/startup.slnf` listing the startup projects
  and build it once (MSBuild builds them in parallel); then run each project with
  `--no-build` and its launch profile.
- **Consequences:** no duplicate builds and no file-lock races between parallel `dotnet run`s.

## D-04 Projects are whole solutions, each with a live workspace

- **Context:** with agents working in several git worktrees, switching solutions must not stop
  running apps or lose open files.
- **Decision:** the `Shell` keeps one `Workspace` per loaded project, alive in the background;
  only the active one renders. Projects load on first use.
- **Consequences:** memory grows with the number of loaded projects; closing a project frees it.

## D-05 One shared settings object

- **Context:** with several workspaces each holding their own copy, saves overwrote each other.
- **Decision:** a single `Rc<RefCell<AppState>>` shared by the shell and all workspaces.

## D-06 MCP server built in, dependency-free

- **Context:** agents need to drive the IDE. Most MCP clients support HTTP; some only launch
  commands.
- **Decision:** a small Streamable HTTP server on `127.0.0.1` inside the app (JSON responses, no
  SSE, no HTTP crate), plus `--mcp-stdio`, a bridge that relays stdio to it. Tool calls run on
  the UI thread through the same methods as the toolbar.
- **Consequences:** agents and the user see the same state. No authentication yet (localhost
  plus Origin checks only).

## D-07 Title bar elements occlude the drag area

- **Context:** on Windows the title bar is reported as the window caption; buttons and tabs
  inside it did not receive clicks (the press became a window move).
- **Decision:** every clickable title-bar element calls `.occlude()`.

## D-08 Design-system resize handles everywhere

- **Context:** the Projects panel is shared by all workspaces, so it cannot be a panel inside each
  workspace's resizable group; a hand-made handle looked different from the others.
- **Decision:** use GPUI Kit's standalone `resize_handle` on the panel's trailing edge, which draws
  the same divider as the resizable groups.

## D-09 Renamed from VS Mini to code-code

- **Context:** "VS" leans on Microsoft's Visual Studio brand.
- **Decision:** the product, binary, settings folder and MCP server are named `code-code`.
  Settings from `%APPDATA%\vsmini` are still read on first start.

## D-10 netcoredbg as the debugger

- **Context:** Microsoft's .NET debugger (vsdbg) may only be used from Microsoft's own tools.
- **Decision:** debug through Samsung's netcoredbg (MIT), over the Debug Adapter Protocol. The
  release packages ship it in a `netcoredbg` folder next to the binary; else the `PATH`; else the
  first F5 downloads it into the user's local app data, with the system's own `curl` and `tar`
  (Windows 10+ has both, and its `tar` unpacks `.zip`), so no HTTP or archive crate is needed. The
  IDE launches the built `.dll` itself (it cannot debug through `dotnet run`), with
  what the launch profile sets.
- **Consequences:** no Edit and Continue. In the protocol mode the app's output comes as events,
  not through a terminal, so its tab takes no input. The download pins one netcoredbg version,
  as the release workflow does; update both together. MCP `start` debugs only when asked
  (`debug: true`), and the debugging tools wait with a short timeout, so a paused or running app
  never stalls an agent.

## D-11 Microsoft's Roslyn language server for C#

- **Context:** go to definition (and later references, hover, completion) needs a compiler's view
  of the solution. The plan was our own Roslyn helper in `roslyn/`.
- **Decision:** use the official `roslyn-language-server` .NET tool (MIT, the server behind the C#
  extension for VS Code) over the Language Server Protocol: one server per .NET project, started
  with its first C# document, opening the solution with `solution/open` (or `project/open`).
  It is found on the `PATH`, else installed with `dotnet tool install --tool-path` into the
  user's local app data, pinned to one version. Editors get it through GPUI Kit's
  `DefinitionProvider`; the workspace opens the target file itself (`show_document`), and
  `lsp-types` is the same version GPUI Kit uses.
- **Consequences:** no C# helper of our own to maintain, and new features (references, hover,
  completion) are requests to the same server. It needs the .NET 10 SDK. Positions cross the
  wire as UTF-16 columns and are converted both ways. Telemetry is off. The tool only ships
  prereleases; update the pinned version deliberately. `roslyn/VsMini.Roslyn` is no longer the plan.

## D-12 Project kinds

- **Context:** code-code opens more than .NET solutions: a folder should open as itself, not as
  the solution inside it, and other kinds of project will follow.
- **Decision:** a `Project` is a .NET solution or a folder (`ProjectKind`), saved with its kind
  in the state (older states listed solution paths only, which load as .NET projects). The
  workspace holds the project; build, run, debug and C# code intelligence ask it for its
  solution and are off without one. A folder's explorer shows its files except `.git` and what
  git ignores, and its watcher ignores the same folders. The .NET tools are installed at start,
  or when a solution is added, only while a .NET project is listed.
- **Consequences:** a new kind is a new `Project` variant, and the compiler lists what has to
  handle it. A worktree folder opens as a folder: agents open a worktree's solution file to build
  there, while the branch button still opens a .NET project's solution in the worktree chosen.

## D-13 A headless engine with frontends

- **Context:** code-code must run without a window, as a service agents pilot through MCP, and
  later with other frontends (a terminal UI). The window and the MCP tools must keep doing
  exactly the same things.
- **Decision:** split the app into crates. `code-code-core` is the engine: projects, workspaces,
  documents, terminals, build, run, debugging, code intelligence and the saved state, with no UI
  dependency. It runs on one thread with its own small runtime (`runtime.rs`: a smol local
  executor, `Model`/`WeakModel` for the state tasks update), which the desktop app drives from
  its UI loop and the service drives with `block_on`. It tells frontends what changed through
  queued `Event`s and keeps revisions of what only a view can apply (replaced text, caret moves,
  focus). `code-code-mcp` runs every tool call as a task on the engine's thread over the same
  methods; `code-code-gui` is one frontend whose views read the engine and call it.
  `code-code serve [path]` runs the engine and the MCP server alone.
- **Consequences:** a feature is written once in the engine, then shown by each frontend and
  exposed as an MCP tool. The engine never asks the user anything: questions (save before
  closing?) belong to the frontend, which then calls the engine. The desktop app owns only
  view state (editors, scroll positions, the open palette, names being typed in the explorer).
  Supersedes the parts of D-04 and D-05 that put the project list in the `Shell`: the `Ide`
  holds it now, and the shell shows it.

## D-14 Project plugins

- **Context:** code-code is an IDE for more than .NET (Node.js next). .NET code (solution
  parsing, `dotnet build`/`run`, netcoredbg, Roslyn, the run toolbar's choices, the
  `create_startup_configuration` tool) was spread through the engine, the window and the MCP
  server.
- **Decision:** a project kind is a plugin. Plugins are Rust crates under `crates/plugins/`,
  compiled in and registered at start. A `ProjectPlugin` gives its kind, "Open" label, icon, the
  files it claims, the tools it installs and its MCP tools; it opens a `ProjectModel`, which
  answers everything kind-specific for one open project (explorer, watched folders, saved
  settings, run menu, build and start plans, debug launch, diagnostics, terminal environment,
  row actions, language server, status). Exactly one plugin handles a project; what no plugin
  claims is a folder (`FolderProject`). The engine, the window and the MCP server only talk to
  these traits. The run toolbar is a generic menu of sections and choices, set over MCP with
  `set_run_options`; plugin MCP tools are listed and routed by the server with a `project`
  argument. The saved state keeps its format: plugin settings sit beside the generic fields.
- **Consequences:** adding Node.js is a new crate and one line in `main.rs`. Plugins cannot be
  added without rebuilding. Supersedes D-12's `ProjectKind` enum: kinds are strings, and a
  new kind no longer touches the engine. MCP's `set_startup` became `set_run_options`, and
  `start`/`restart` take `options` instead of `startup`/`configuration`.

## D-15 Node.js packages

- **Context:** the second plugin (D-14). A Node.js project is a folder, not a project file; it
  usually has nothing to build before running; its scripts start several Node.js processes
  (`npm run dev` is npm, then the app); TypeScript and JavaScript share one language server.
- **Decision:** the `nodejs` plugin claims folders with a `package.json` (a plain folder saved
  earlier opens with it at the next start). The run menu is the `package.json` scripts; the
  package manager comes from `packageManager` or the lock file. F5 runs the script directly,
  after `install` when dependencies are declared and `node_modules` is missing, so the build
  step of a start plan became optional; Build runs the `build` script. Debugging uses js-debug,
  VS Code's JavaScript adapter, downloaded from its GitHub release and run as a TCP server; the
  engine supports server adapters and the `startDebugging` child sessions they ask for, each a
  session of its own sharing the app's output. Code intelligence is TypeScript 7's native
  compiler in `--lsp` mode, installed with npm, rather than `typescript-language-server` (which
  needs the JavaScript `tsserver` TypeScript 7 no longer ships). A server names the
  `languageId` of each file it reads, since one server reads four languages.
- **Consequences:** the engine can host any adapter that serves sessions over TCP (Chrome,
  Python's debugpy). Debugging and code intelligence need Node.js (and npm for the first
  install) on the `PATH`. The language server is TypeScript 7 whatever the package depends
  on, so a package on an older TypeScript may see small differences in definitions.

## D-16 Remote projects through remote plugins

- **Context:** a project can live on another machine (a build server, a VM, a laptop on the
  desk) and should be worked on from here as if it were local, while the other machine's own
  code-code window, or a headless one, keeps showing the same workspace. Other ways of
  reaching a remote (a "t3 code" remote, say) should plug in the same way.
- **Decision:** a remote is a plugin. `RemotePlugin` (`code-code-core`'s `plugin/remote.rs`)
  sits beside `ProjectPlugin`: it gives the Add Project entry, a `Flow` of palette steps that
  ends with a `RemoteProject`, how to restore one from the state file, its MCP tools, and how
  this engine serves other machines. A `RemoteProject`'s `RemoteWorkspace` is read through the
  same `WorkspaceState` trait as a local workspace and changed with the same `Command`s, so the
  window and the MCP server hold either behind a `WorkspaceHandle` and never ask which. The
  first plugin, `code-code-remote` (`crates/plugins/remote`), reaches it over ssh like VS
  Code's Remote-SSH, needing nothing on the remote's `PATH` while a code-code runs there:
  every code-code listens on a local TCP port, with the port and a token in a private
  `remote.json`. ssh asks the remote's shell which it is (PowerShell, cmd or POSIX), reads that
  file in its syntax, and carries the connection to the port with `ssh -W`. When none runs,
  ssh runs `code-code --remote-stdio`, a hidden mode that starts `code-code serve` and relays
  stdio to it; it is not in the help and not meant for people. The local
  engine keeps a replica of the remote workspace, updated by batched diffs; typed text travels
  as deltas checked against the document's version. MCP calls naming a remote project are
  forwarded to the remote's own tools.
- **Consequences:** commands stay code-code commands (the palette, menus, MCP tools); there is
  no user-facing CLI for remotes. Passwords (and the first "trust this key?") are asked the way
  Remote-SSH does: ssh runs code-code itself as its `SSH_ASKPASS` helper, which hands the prompt
  to the code-code that started ssh (a local port and token); the engine raises an
  `Event::Ask` and the window asks in the palette's place, while `serve` declines. A password that let
  the connection in is kept in memory for that machine's port forwards. When `code-code` is not
  on the remote's `PATH`, the flow (or the MCP tools' `program` argument) says where it is. A remote project's files are never on this
  machine: Open Containing Folder is hidden for them. Two frontends typing in one document at
  the same moment resolve by resending the whole text. Supersedes D-13's statement that
  frontends call the engine's methods directly: they send `Command`s through a handle.

## D-17 Go modules and Cargo packages

- **Context:** the next two plugins (D-14). Both languages build before they run, with one
  command each, and both have a debug adapter and a language server that VS Code uses.
- **Decision:** the `go` plugin claims folders with a `go.mod` or `go.work`. The run menu is
  the module's `main` packages, found by reading each folder's package clause (cached by
  modification time), and Debug/Release (Debug adds `-gcflags=all=-N -l`). F5 runs
  `go build -o` into a temporary folder, then the program; Build is `go build ./...`. Delve
  and gopls are installed with `go install`, pinned, into the tools folder; Delve runs as a
  DAP server (`dlv dap`) that launches the built program (`mode: exec`).
  The `rust` plugin claims folders with a `Cargo.toml` and reads the package or workspace
  with `cargo metadata --no-deps`, again only when a manifest or a folder Cargo finds programs
  in changes. The run menu is its binaries and examples, and Debug/Release. F5 runs
  `cargo build --message-format=short` for the one program, then runs it from the target
  folder; Build has no rebuild, since Cargo has none. Debugging uses CodeLLDB, VS Code's LLDB
  adapter, downloaded from its GitHub release (the `.vsix` is a zip) and run as a TCP server,
  in evaluation console mode, breaking on panics. rust-analyzer comes from the rustup
  toolchain. A plugin's `DebugLaunch` can name scopes to leave out of a frame's variables, as
  CodeLLDB lists every static, global and register beside the locals.
- **Consequences:** debugging and code intelligence need Go, or Cargo (and rustup for
  rust-analyzer), on the `PATH`. The first Go module listed takes a minute or two to install
  its tools, since `go install` compiles them. CodeLLDB brings its own LLDB, so no system
  debugger is needed.

## D-18 The Lead, and machines instead of remote projects

- **Context:** each machine runs a code-code with an agent (Claude) in its left terminal,
  leading the work there. From one machine the user wants to talk to the agent working on
  another, and to see that machine as it sees itself. Tabs in the left panel only got in the
  way of that one terminal.
- **Decision:** the left panel is the **Lead**: one terminal, no tabs. It is a workspace the
  engine owns (made with its shell the first time it is asked for), so any frontend can show it,
  the window of another machine included; the panel is only a view of it. Remote work is added
  per **machine**, not per project: a `RemoteMachine` brings all its projects (the list follows
  the ones it has open, pushed by its server) and its Lead (attached like a project). The
  Projects panel's machine filter is the machine the panels show: another machine's projects
  come with its Lead in the Lead panel. Over MCP, `project: "@lead"` is the Lead, and
  `machine` runs any project tool on another machine as if called there. A terminal shown by
  several windows has one grid: the window that sized it last; the others offer to fit it to
  themselves again.
- **Consequences:** closing a remote project closes it on its machine, since the list is that
  machine's. Remote projects saved without their machine (from Add Remote Project) are not
  restored: add the machine. Reaching a machine through another one (a machine of workpc,
  seen from here) is left for later: `machine` forwarding already works the same at every hop.
- **Amended:** the Lead and the filter are chosen apart. The Lead panel shows the Lead picked
  last (the button on a machine's bar in the always-grouped Projects panel, or adding a
  machine, from the Lead panel's header); the filter's **Follow the Lead** shows the projects
  of whichever machine that is. Picking a machine in the filter no longer moves the Lead.
- **Amended (D-21):** the Lead is a chat with the agents of its machine, in its home folder,
  no longer a terminal.

## D-19 Going from machine to machine, through the machines that added them

- **Context:** workpc runs a code-code that added machines of its own (buildbox). From this
  machine, the user wants to reach buildbox's Lead and projects as workpc sees them, without
  copying ssh keys to workpc or reaching buildbox from here.
- **Decision:** a machine's code-code relays. `OpenTunnel` asks workpc's server to connect to
  a machine it added, the way workpc connects anywhere, and to pass the protocol's messages
  both ways inside the connection to workpc. Here, a `Host` whose transport is such a tunnel
  is like any other, so attaching, the Lead, projects and MCP calls work unchanged, and
  tunnels nest. A machine reached so is named by its path (`workpc/buildbox`); servers say
  which machines they added (`WatchMachines`), and the engine keeps them in its list while
  the machine that added them is connected. The Lead panel's header is the path: back one
  step, and `./workpc`, `../buildbox` (a dot per machine from here) as a menu of the
  machines beside it. **Follow the Lead**, the default once a machine is added, shows in the
  Projects panel what the Lead's machine's own panel shows: its projects and its machines'.
- **Amended:** the Projects panel always follows the Lead; its filter menu is gone. Picking
  between all projects, one machine's and the Lead's confused more than it helped: the panel
  shows the Lead's machine and the machines it added, and the Lead panel picks the machine.
  Removing a machine moved to its bar's right-click menu.
- **Amended again:** the Projects panel is a tree rooted at the Lead's machine. Its projects
  come first under the panel's header, whose + opens a project there; each machine it added
  is a collapsed node (remote icon, `user@host`, Lead and + buttons) that, expanded, connects
  and shows its projects and the machines it added, as deep as they go.
- **Consequences:** only machines added here are saved; the others come back from the
  machines that added them. A password an inner hop asks for cannot be typed from here: the
  machine that reaches it needs keys of its own. A page an app opens on a machine reached
  through another opens here without its port brought over.
- **Amended:** a password an inner hop asks for is typed here (protocol 2). The machine that
  reaches it has its `ssh` ask through the askpass helper, as for its own connections, and
  sends the prompt to the client that opened the tunnel (`TunnelAsks`), which asks its user:
  the desktop in the palette, the phone on the machine's screen. A client older than that has
  its tunnel fail at once instead. The passwords `ssh` got in with are kept in memory, by
  machine, for as long as code-code runs there, and shared by all the connections to the
  machine: a phone connects again too often to be asked each time. One that no longer lets
  `ssh` in is forgotten.
- **Amended:** a machine is edited and removed the same wherever it was added. Only the machine
  that added it keeps it, so the others have that one change it (`ChangeMachines`, asked until
  then only by a machine's own UIs), and their lists follow. An edit that does not answer at the
  new address is taken back there. Disconnecting is each UI's own: it ends that UI's
  connections to the machine and to those behind it, and they stay ended until its user turns to
  the machine again.

## D-20 The projects' chats, from agent-chat

- **Context:** the user wants a chat with coding agents per project, in a panel between the
  Projects panel and the workspace, for remote projects too. agent-chat (`../agent-chat`)
  has it, taken from Agentloft (Apache-2.0): a GPUI view, and a host process that runs the
  agents and keeps the threads, which the view is a client of.
- **Decision:** code-code embeds agent-chat's view (`ChatView`) in a Chat panel and uses
  agent-chat's host as it is, on the machine the project is on. The view talks to the host
  through a `Link` code-code gives it: here, `agent-chat-host bridge` started as a child;
  on another machine, a chat channel of the remote protocol (`OpenChat`, protocol 2), whose
  server end starts the bridge there. So a remote project's chat goes through the
  connection code-code already has (passwords, relays through another machine), and only
  messages and events cross it; what is typed stays here. A project's chat opens the
  thread of its folder that changed last; the host is the only record of threads, so the
  panel and the MCP tools (`list_chat_threads`, `send_chat_message`, `get_chat_thread`,
  `stop_chat`; `show_chat` in the window) see the same ones. The engine remembers only
  which project's chat shows. agent-chat's client runs on a tokio runtime of its own.
- **Amended:** the Chat panel and the Lead (D-21) open on agent-chat's list of threads (after Agentloft's sidebar), not
  on the latest thread; a row or a new thread opens the chat, whose Threads button goes back.
  A list shows only the threads of its folder (its project at the host), so two projects of
  one machine list different threads.
  The MCP tools still take the thread that changed last when none is named.
- **Amended:** each chat (the Lead of a machine, a project's) opens where it was left, even after
  a restart: the window's state keeps the thread it showed by machine and folder, and a chat
  left on its list opens on it again.
- **Amended:** what a chat asks of Agentloft's side panel opens in the IDE instead, in the
  project holding the thread's folder. A turn's **Open diff** shows its Changes tab with the
  turn's first file selected and its diff open (at first the working tree's changes; now the
  turn's own, as chosen among the Past Turns there); a subagent is a tab of its terminal panel showing Agentloft's subagent view, a tab of
  the window's own, as the Debug tab, not one the engine keeps (since D-31, a tab of the
  editor area). The window acts once the
  chat's update is over, since showing a project updates the panels holding the chat.
- **Consequences:** releases ship `agent-chat-host` beside code-code, and each machine needs
  it beside its code-code. code-code builds with agent-chat checked out beside it. The
  chat's keys are bound in its own key context (`AgentChat`), without its Quit. An approval
  an agent waits for is answered in the panel; MCP only sees that it waits.

## D-21 The Lead is a chat

- **Context:** the Lead was a terminal per machine (D-18) where the user started the agent
  leading the work there. On another machine every key crossed the network, as in any remote
  terminal. The projects' chats (D-20) do better: the composer is here and only messages
  cross.
- **Decision:** the Lead is a chat with agent-chat's host on its machine, in the home folder
  there, starting on its list of threads. The Lead's terminal is gone: the engine keeps no Lead
  workspace, a remote machine no longer serves one (`Attach` takes a project's path), and its
  `Welcome` says its home folder instead. The Lead panel keeps its header (the machine path,
  back, adding machines) and shows the chat of the Lead's machine, or why it cannot be reached.
  Over MCP, `project: "@lead"` names the Lead's chat for the chat tools; the terminal tools and
  `get_status` refuse it. A file a chat names opens in the project of that machine holding it,
  so the Lead and the projects' chats open files the same way.
- **Amended:** the Lead starts project agents in the projects' chats, not in their terminals:
  the default suggestions for agents say `send_chat_message` with `new_thread`, then `show_chat`
  with that `thread`, which opens the project's Chat panel at it, and `get_chat_thread` to
  follow it.
- **Consequences:** the Lead and a project's chat show in one window together, so agent-chat
  finds the store a row belongs to by its thread rather than by its window. An agent that
  used the Lead's terminal over MCP talks to the Lead's chat instead.

## D-22 The chat's crates live in this repository

- **Context:** the chat came from agent-chat (D-20), a proof of concept in a repository of its
  own, checked out beside this one and depended on by path (`../agent-chat`). Its code was
  not committed anywhere, so a clone of code-code did not build, and changes to the chat were
  made outside this repository.
- **Decision:** the crates code-code uses move here, under `crates/agent-chat`: `core`,
  `host`, `connect`, `chat-ui`, and the empty `workspace-hack` that stands in for Agentloft's.
  They keep their names (`agent-chat-*`) and each file's line saying what it takes from
  Agentloft and what was changed. agent-chat's standalone window (`app`) and command line
  (`cli`) stay behind. Its documents move to `docs/agent-chat`.
- **Consequences:** `cargo build` builds `agent-chat-host` beside code-code, with no second
  checkout. Agentloft's crates keep their pinned `rev`. agent-chat is no longer needed.

## D-23 Reference counts from document symbols and references

- **Context:** a row above each type and member says how many places use it, as Visual
  Studio's CodeLens and VS Code's do (BR-24). The protocol's own `textDocument/codeLens`
  differs from server to server: Roslyn and rust-analyzer offer reference lenses in their own
  shapes, gopls none, and TypeScript's only behind settings.
- **Decision:** the engine counts them the same way for every language server: the
  document's symbols (`textDocument/documentSymbol`), kept to types and the members other
  code calls (not fields, variables or namespaces), then `textDocument/references` for each,
  declaration aside. Counts are an answer to `Command::ReferenceCounts`, not workspace state,
  as definitions and searches are; frontends ask again when
  `WorkspaceState::references_revision` grows (the project loaded, a document the server reads
  changed). The desktop app makes room with the editor's spacer rows (GPUI Kit's
  `SpacerProvider`) and draws the counts over them, where the editor laid its lines out in
  the same frame. The remote protocol goes to 5.
- **Consequences:** one request per symbol, all sent at once, for the active document only,
  half a second after the last change. Until the counts come back the rows of the last ones
  stay where they were, so after an edit that adds lines a row can stand one line off for that
  half second. Counts appear only once the server has loaded the project, rather than
  showing zeros before it has; a server whose plugin names no `loaded` notification
  (rust-analyzer, gopls, TypeScript's) is asked at once, so its first counts can miss places
  while it still indexes.
- **Amended:** the engine follows the work a server reports (`$/progress`: fetching, indexing,
  with its percentage) and says it per project (`WorkspaceState::server_work`, the status bar,
  `get_status`); the counts are asked again when all of that work has ended, so a server
  that reports its indexing (rust-analyzer, gopls) gets right counts without a `loaded`
  notification.

## D-24 Live diagnostics for agents, from what the server reports and answers

- **Context:** an agent that changed code learned what it broke only from a build, and read
  the build's output for it, after every step. The language servers already find the errors
  as the code changes; the engine ignored what they said. They say it in two ways: gopls
  reports by itself (`textDocument/publishDiagnostics`), Roslyn and TypeScript 7's server only
  answer when asked (`textDocument/diagnostic`), and rust-analyzer does both, answering its own
  checks and reporting `cargo check`'s. Agents mostly edit with their own tools, on the disk,
  where no server looked: gopls and TypeScript's watch no files themselves.
- **Decision:** the engine keeps the problems per file, both what a server reports and what it
  answers, and asks the servers that answer half a second after the last change, as an editor
  does. It keeps the server's view the disk's: the watcher's changes go to the server
  (`workspace/didChangeWatchedFiles`), and the files the server reads that changed on the disk
  are handed to it and followed like open documents (up to 50 at once, more is a checkout; at
  most 100, the oldest closed first), so a file an agent edited is checked whether or not a
  tab shows it. Saves are told (`didSave`), which is what makes rust-analyzer run
  `cargo check`: without it rust-analyzer misses what only the compiler finds (unknown names,
  the borrow checker). Agents read the problems with `get_diagnostics`, which first waits for
  the server to have caught up: no change of the disk still on its way, no work reported, a
  word (or two seconds) since each file's text changed, then 400 ms of quiet. The answer is
  compact: counts of every severity, then errors and warnings by default, grouped by file, the
  worst first, with a limit and `truncated`; any severity can be asked for. The activity log
  adds `diagnostics_changed`. No `Command` and no change to the remote protocol: a remote
  project's call runs on its machine, as the other code intelligence tools do.
- **Consequences:** an edit is answered in about a second in C#, TypeScript, Go and Rust (a
  larger Rust crate takes as long as its `cargo check`). Saving a Rust file now runs
  `cargo check` in the background, in the window too, as rust-analyzer does in other editors;
  it shares the build's target folder, so a build started meanwhile waits for it. A server
  that says nothing after a change (its findings did not change, or it is slow) costs the two
  seconds, and the file is listed as `unconfirmed`. Roslyn and TypeScript's answer only for
  followed files, so a file nobody touched that the change broke shows only once asked for, or
  in the next build. rust-analyzer's own finding and the compiler's of the same problem are
  both listed. The editors do not draw the problems yet; the state they would read is the
  same.

## D-25 Updates install with the Windows installer, when the user asks

- **Context:** code-code said when a newer release was out and linked to its page; updating
  meant downloading the package and unpacking it by hand. A program cannot replace its own
  executable on Windows while it runs, and the user wants nothing installed without asking.
- **Decision:** releases ship an MSI for Windows (`installer/code-code.wxs`, WiX 5), per
  user in `%LOCALAPPDATA%\Programs\code-code`, so installing needs no administrator rights.
  Its options (PATH, Start menu shortcut, desktop shortcut) are features, which a newer MSI
  migrates, so it can run without its dialogs and keep them. The status bar's update notice
  downloads the release's MSI when clicked, checks it is the release's own file (from the
  repository's release downloads, with the SHA-256 GitHub keeps of it), and a second click
  closes code-code the way closing the window does, starts `msiexec /passive RELAUNCH=1` and
  quits; the installer replaces the files and opens code-code again. `code-code update` does
  the same from a terminal, without reopening. A code-code unpacked from a package gets the
  installer with its dialogs, and is installed beside the package. Linux and macOS keep
  their packages; the notice opens the release's page there.
- **Consequences:** the packages are not signed, so the digest is what vouches for the
  download, and Windows SmartScreen may warn the first time the MSI is run by hand. A
  release without an MSI (all before this one) still opens its page. Uninstalling is
  Windows' Installed apps.

## D-26 SQL servers through each engine's own driver

- **Context:** a machine gets SQL servers besides its solutions and folders: browse their
  databases, open a table's rows and edit them, write queries with completion and run them.
  PostgreSQL and Microsoft SQL Server are required, others may follow. A query tool runs
  whatever the user writes, so it reads columns whose types it learns only from the answer,
  cancels a statement that runs too long and reads the catalog of each engine. sqlx, the
  common Rust toolkit, checks known queries at compile time, dropped SQL Server in 0.7 and
  is awkward with columns of unknown types.
- **Decision:** a crate of its own, `code-code-sql`, with one `Connection` trait and a driver
  per engine behind it: tokio-postgres for PostgreSQL (statements one at a time through the
  extended protocol, so each result has its columns' types; any type decoded from its binary
  form, or kept as its text or bytes), tiberius-ng for SQL Server (the maintained
  continuation of tiberius; a script runs batch by batch, split at `GO`). Values are one
  `Value` for every engine. Both run on a small tokio runtime of the crate's, beside the
  engine's executor, as the chat does. TLS is rustls with its default provider, aws-lc-rs.
  The password is not part of a server's settings. Edits of rows are statements found by the
  row's key, applied in one transaction, each of which must change exactly one row.
- **Consequences:** another engine is another driver behind the same trait. SQL Server's
  driver reports no row counts for a batch that returns no rows, and no `PRINT` messages.
  A result is kept to a number of rows, but PostgreSQL still sends the rest, which is read
  and dropped; tables open with a `LIMIT`. Windows (Kerberos) and Entra ID sign-ins are not
  there yet. aws-lc-rs is a C library built with the crate.
- **Amended:** the drivers are the SQL plugin's `drivers` module (`crates/plugins/sql`), not a
  crate of their own, so that code-code without the plugin holds nothing of SQL.

## D-27 Plugins show more than files: forms, trees, views and runnable texts

- **Context:** a SQL server is a project with no files: it is added from a form, its
  databases replace the explorer, its queries are tabs never saved that run in a database,
  and its results, a table's rows and its design are grids, some of them edited and then
  applied. All of it is the SQL plugin's, and other plugins should be able to show such
  things too, in the window, to agents and on other machines alike.
- **Decision:** the engine gets a general API with no SQL in it (`plugin/view.rs`). A plugin
  describes a creation `Form` (which it can test first), answers a tree's children and each
  item's actions, runs a text in a context and gives completions, and answers what the user
  does with `Effect`s: open a view, open a text, show results, read a tree item again, say
  something. The workspace keeps the tree, the views (as `Content::View` documents and as
  tabs of the bottom panel), scratch documents with their context and the edits of a grid;
  a grid's changes go back to the plugin only to describe and apply them. Everything is in
  `WorkspaceState`, so the replica of a remote workspace shows it as it is, and the MCP
  tools (`get_tree`, `run_query`, `edit_view`...) are generic. The SQL plugin
  (`crates/plugins/sql`) is the first user; a server's settings are a folder of code-code's
  configuration folder, which the plugin claims, its password in a file only the user reads.
- **Consequences:** the remote protocol changed (version 8). A view is drawn from the
  workspace's state, not copied into the window. The dialog and `create_project` add a SQL
  server on this machine only; one on another machine is not there yet, though its servers
  show and work as its other projects do. The password is not in the system's keyring yet.
- **Amended:** a machine added here makes such projects too, as if they were added there. Its
  `Welcome` lists its plugins' forms, and the dialog asks it to try, make and change one
  (`TestForm`, `CreateProject`, `EditForm`, `EditProject`; protocol 11), so the server
  connects from that machine and its settings and password stay there.
- **Amended:** the protocol starts again at 1. Versions that differ connect, and the
  machine's row shows a warning; what one side says that the other doesn't know fails.


## D-28 The chat registers code-code's MCP server, which serves each agent its own project

- **Context:** agents reached code-code only when the user had registered its MCP server in
  each agent's own settings, on every machine. A project's chat runs its agents in the
  project's folder, yet a call naming no `project` acted on the project shown in the IDE,
  so an agent had to ask which project it was in, or act on another one.
- **Decision:** `agent-chat-host` gives every agent session `code-code --mcp-stdio` of the
  code-code installed beside it, as the `code-code` MCP server (`HostOptions::mcp_servers`).
  The stdio bridge puts the folder it was started in, the agent's, into each tool call's
  `_meta["code-code/folder"]`; a call naming no `project`, `path` or `machine` acts on the
  project of this machine whose folder holds it. The bridge marks `initialize` and `tools/list`
  the same way: the handshake names the project, with what its plugin says of it
  (`ProjectModel::agent_brief`: a SQL server's engine, address and login), and the tool list
  keeps the tools whose `Feature` the project has (files, a run menu, a tree, queries, views)
  and its own plugin's tools. The Lead works in its home folder, in no project, so its calls
  act on the project shown and it lists every tool, as before.
- **Consequences:** chats need no registration, and a server registered by hand gets the
  folder default as well. A project chat's agent does not see a tool its project lacks, but
  can still call one by name. The database selected in a query tab changes while the agent
  works, so it is not in the handshake; `run_query` takes the database as `context`. One registered by hand too may appear twice to the agent. Sessions
  started before the host restarts keep what they had.

## D-29 A query's results show under it, and a SQL server has no terminals

- **Context:** a query's results were tabs of the bottom panel, among the terminals, so
  the results of several queries mixed there and the bottom panel was open for a SQL server
  only to show them; a server has no folder for a shell to work in.
- **Decision:** the results of a run belong to the document that ran
  (`Document::results`, a `ResultView` per result and the messages): its tab shows them under
  its text, the line between them dragged to resize them (`results_height`, one height for
  every query), and closing them leaves the query open. A run is always of a document:
  `run_query` with text only opens a query tab for it. `ViewTarget::Result` names a result
  by its id (`view:3`). A project model says whether it has terminals
  (`ProjectModel::has_terminals`); a SQL server's has none, so no bottom panel, no Terminal
  in the View menu, and agents of its chat are not offered the terminal tools.
- **Consequences:** the remote protocol changed (version 9). Closing a query drops its
  results. A subagent's tab, which shows in the bottom panel, does not show over a SQL server.

## D-30 A chat's agent works for its chat's project, wherever its thread works

- **Context:** the MCP server knew a project chat's agent only by the folder it works in
  (D-28). A chat may start a thread in another folder (the panel's folder picker,
  `send_chat_message` with `folder`): its agent then acted on whatever project held that
  folder, or on the project shown in the IDE, which changes as the user moves between
  projects. The chat's checkpoints around each turn were Agentloft's, which the user's git
  tools show as commits by Agentloft under `refs/agentloft/checkpoints`.
- **Decision:** the host starts each thread's `code-code --mcp-stdio` with `--thread <id>`
  (`CoreOptions::mcp_servers_for`), and the bridge puts the thread into each request's
  `_meta["code-code/thread"]` besides the folder. The server takes the project from the
  thread first: a thread a chat started in another folder (`chat_threads_elsewhere`) works
  for that chat's project, none for the Lead's; any other works for the project holding its
  folder, as before (`Origin::project`). The checkpoints are made by code-code
  (`checkpoints@code-code.local`) under `refs/code-code/checkpoints`, with the work tree
  snapshot still `loft-git`'s.
- **Consequences:** `thread.rs` is no longer an unchanged copy: its MCP servers and
  checkpoints differ from Agentloft's, which an update merges again. Checkpoints taken
  before stay under `refs/agentloft/checkpoints`; neither kind is deleted yet. A thread
  started elsewhere from the panel of a remote machine's project is remembered by this
  machine, not by the one its agent runs on, so there its agent still goes by its folder.
  Sessions started before the host restarts keep the bridge without `--thread`.

## D-31 Agents publish pages to the browser; subagents open in the editor area

- **Context:** agents explain with diagrams, charts and reports better than with text, as
  Claude's artifacts do, but GPUI has no web view, and a page that runs scripts needs a
  browser. The chat showed subagents as tabs of the terminal panel, which the user keeps
  closed with the editor, and nothing in the chat listed a thread's subagents; its Threads
  button was an icon that did not read as a button.
- **Decision:** an agent publishes a self-contained HTML page with `publish_artifact`; the
  same title makes a new version. code-code keeps the versions on the chat's machine and its
  MCP server serves them over HTTP; the page polls its version and reloads itself, so the
  user's own browser follows the agent's updates. The page is sandboxed by its
  Content-Security-Policy (an opaque origin, no requests but its versions, scripts from a few
  CDNs only), so it cannot call `/mcp`. The chat shows a publish as a card that opens the page
  in the system's browser; another machine's page is proxied through `get_artifact`. The
  chat's header has an Artifacts button whose menu lists the thread's artifacts, then its
  subagents as a category of their own, and a labelled Threads
  button back to the list. A subagent opens as a tab of the editor area, after the
  documents, rather than of the terminal panel.
- **Consequences:** a page cannot fetch data: what it shows is in it. Artifacts are never
  deleted yet. A subagent that publishes publishes for its main thread, whose id its bridge
  has. The browser reaches another machine's pages only while that machine is connected.
  A subagent's tab hides the document shown until a document is selected or opened.

## D-32 A chat keeps its active threads at hand; it has no terminal threads

- **Context:** the list of threads and a thread's chat were two screens: going to another
  thread took the Threads button, finding the thread and opening it, which was slow and
  confusing, and the panels left no room for a list beside the chat. Terminal threads (a shell
  in the chat's folder for an agent's own CLI) were not used.
- **Decision:** the Threads button becomes a grouped button: Threads (the list), one dot for
  each active thread, and **+** for a new thread. A thread is active once it shows or starts
  working, until the user closes it or it sits a day without showing, working or waiting for
  them; it is unread when it finishes while another thread shows. The dots open a drop-down of
  the active threads, to switch to one or close it; the list shows them first. The chat
  decides what is active; the engine remembers each chat's active threads in the saved state,
  and `close_chat_thread` closes one (D-40), `list_chat_threads` says which are.
  Terminal threads, their shells and `open_terminal_thread` / `close_terminal_thread` are gone.
- **Consequences:** a thread an agent starts working on becomes active, so it shows up by the
  Threads button. A new thread left without a message closes. How long an idle thread stays
  active is fixed (a day): code-code has no settings screen. The remote replica keeps carrying
  a list of terminal screens, though only the panel's shows now.

## D-33 GPUI on phones

- **Context** The phone app connects only to remote machines. The existing
  chat combines GPUI entities with streaming, tool output, questions and approvals.
  Separate renderers would duplicate behavior across clients.
- **Decision** Use GPUI Kit on Android and iOS. Share `agent-chat-ui` with
  desktop and adapt its layout for touch. Keep phone navigation in GPUI and
  use platform hosts for OS integration. Access remote agents through a
  linked stream. Keep local project management on the computer.
- **Consequences** Mobile GPUI support is experimental. Validate the shared
  chat on devices first and isolate any platform patches. See the
  [implementation plan](mobile.md) for milestones and acceptance tests.

## D-34 The phone speaks the desktop's protocol, from one definition

- **Context** The phone first read a copy of the remote protocol's messages,
  written without the engine's types, which tests kept in step with the
  plugin's. Showing what the desktop shows of a project (Running, Building,
  unsaved files) needs the messages it left out: attached workspaces and their
  updates, which carry the engine's types.
- **Decision** One definition: `code-code-remote-protocol` holds the messages,
  their framing (blocking and async) and the workspace data they carry, with
  the engine's types. The remote plugin and the phone both use it; the phone
  carries `code-code-core`, which builds for Android and iOS, and runs no
  engine of its own.
- **Consequences** A message changes in one place for both. The phone app is
  larger by the engine crate's dependencies (the terminal, file watching, zip).

## D-35 A thread works in a workspace of its project, which the host records

- **Context:** every thread of a project's chat worked in the project's folder, so two agents,
  or an agent and the user, edited the same files; and the MCP server found a thread's project
  by its folder (D-28, D-30) and acted on the project the IDE showed, which the user changes.
  A project that is not files (a SQL server) had nothing to give a thread of its own.
- **Decision:** a project's plugin offers the workspaces its threads can work in
  (`ProjectPlugin::thread_choices`): the original project, shared (`reuse_original`); a Git
  worktree of the thread's own, opened where the project is in it (`mapped_checkout`, which
  files projects and folders offer, with `local`); or a model the plugin makes for the thread
  (`new_instance`, a SQL server's session). The host records the choice with the thread
  (`Thread.ide_binding`, through `CreateProjectThread` / `CreateWorktreeThread`, which an older
  host refuses rather than ignores), and for a worktree the branch and commit the original's
  checkout was at when the thread was made (`checkout_origin`). The worktree is made under the
  chat's home, on a branch `code-code/<name>`, when the first message is sent or the user opens
  it; until then the thread can work in the project instead. The engine opens a thread's
  workspace as its project's child, never listed. MCP calls of the thread's agent act on it,
  found by the thread from the host, whatever the IDE shows. A new thread works in the project
  unless a worktree is asked for: an agent's by `workspace`; a person's **+** pins the commit, so
  the thread can move to a worktree from it until its first message, or to one of the
  repository's worktrees made before (`ListThreadWorktrees`), on the branch it has, which the host
  checks and never switches unless asked. While the thread does not work, the user may switch
  the branch its folder is on (`SetThreadBranch`, `git switch` forcing nothing; a worktree not
  made yet is made on the branch chosen), and its agent is told with its next message; a
  thread's own worktree may thus be on another branch than `code-code/<name>`. The host
  also records who made a thread (`ChatRole`): only the Lead's agents are told how to hand work
  over (D-30's delegation advice leaves the editable suggestions, whose old default is retired).
- **Consequences:** a worktree is never deleted, reset or moved by code-code, and a thread working
  in one cannot be deleted yet: what to do with finished work is left to the user. The remote
  protocol is 2 (`AttachThread`, `ThreadTool`, `NewThread`, which has a remote project's
  machine say what a person's new thread is made with); an older machine is told to update rather
  than shown the project instead. The thread switch moves to the window's title bar, since it
  chooses what the project shows as well as what the chat shows; the thread's title stays in
  the chat's header, with where the thread works.
- The host increments the workspace revision whenever a thread changes where it works.
  A move before the first message
  (`ChooseThreadWorkspace`, which makes a worktree chosen at once), the first message
  (`SendMessageAt`) and an action on the thread's workspace from another machine (`AttachThread`,
  `ThreadTool`, remote protocol 2) name the revision they were made for, and are refused, changing
  nothing, once it is stale; a client looks again rather than guessing. The engine keeps each
  project's workspaces by what they are (the original, a checkout two of its threads share, a
  plugin's instance of one thread, a destination on another machine), finds a thread's without
  showing it, and the window shows it only while no other choice came since, saying so while it
  opens or when it cannot (Retry, Open Original); clicking a project shows its own files. What a
  chat asks for a thread (a file, Changes, a command) is carried out in that thread's workspace.
  MCP calls go by what each tool acts on and who calls: a thread's agent acts on its workspace,
  any other caller on the project shown, never on what the IDE shows by accident. Chats and what
  is remembered of them belong to an exact owner, so two projects of one folder, and machines with
  the same paths, keep theirs apart. The desktop, the phone and MCP make a new thread the same way:
  the project's plugin lists and sets up its choices on the project's machine, and a person is
  asked only when there is something to choose. Closing a project reviews what is unsaved in all
  its workspaces, here or on its machine, and discards only what was reviewed. A branch switch of
  a checkout and an agent's turn there exclude each other, each refused while the other runs; an
  agent may still switch the checkout it alone works in, in its turn (`SwitchBranchInTurn`).
  Still open: the stricter clean-tree rule for switching, moving a started conversation, linking a
  checkout already listed as a project of its own (refused for now), and what to do with
  finished worktrees.

### D-35 implementation boundaries

- Desktop navigation has one generation in `Ide`. A project chat subscribes to a requested
  thread once the host lists it for that project. The conversation can appear while the shell
  resolves its workspace. A notice covers the previous editors and hides their Git status
  until the workspace opens. An MCP file reveal already has a resolved workspace and sends the
  panel a single `Reveal` without opening a hidden panel or starting another selection. A newer observation
  invalidates old handles even when the new destination cannot be opened. Loaded buffers stay
  in their project's registry.
- The host applies the same ownership check to explicit IDs and to `ListChatThreads` before
  choosing the latest conversation or limiting the list. A thread created in another folder
  still has to belong to the right owner. The Lead and unbound IDE operations keep working in
  the original checkout.
- A draft remembers whether it successfully acquired its private worktree, including after a
  return to Local. On first adoption, recovery verifies the planned checkout and starting
  commit. A failed move holds the unsent message until a new choice succeeds or the user
  confirms the exact current revision. Confirmation never sends the message.
- Remote thread operations require a workspace revision. Older clients can still use ordinary
  project tools. Each replica drops its server workspace ID on disconnect and ignores late
  replies from the previous attachment, even when it reconnects to the same server.
- The IDE checks unsaved documents on the project machine. `SetThreadBranchAt` carries the
  observed revision through to the host actor. Older clients must update to switch a versioned
  thread. MCP clients choose Local or a pre-existing worktree separately from switching its
  branch. A new private worktree can still be created on a chosen branch in one request.
- Each Git checkout keeps an empty `code-code.activity` in its private Git directory. The IDE
  and host lock that file for the duration of a switch or turn. The directory must be writable.
  Leaving the file in place gives competing processes the same lock even across restarts.
  Linked worktrees have separate locks. IDE branch changes do not require a running chat host.
  Independent Git commands and external agents outside code-code do not acquire this lock.

## D-36 A remote project survives its connection

- **Context:** when a connection ended, the chats connected again by themselves but the project
  stayed disconnected until it was clicked, and what was typed in it meanwhile was dropped
  without a word. A network that went away silently was noticed only on returning to the window.
- **Decision:** ssh probes a silent machine every 15 seconds and gives up after three, as the
  phone and the chats over ssh do. A replica attaches again by itself for as long as its
  connection is lost, until the user declines a password. It keeps its documents and their
  text while disconnected, and sends what is unsaved once attached. The machine's text wins only
  where someone else changed it, or its file, since; the user is then told. Ids start at the
  second the engine started in, so a client never takes a document of an engine started again
  for one it has open.
- **Consequences:** no message to dismiss for a connection that comes back: the status bar says
  it. The options override `ServerAliveInterval` and `ServerAliveCountMax` of `~/.ssh/config`.

## D-37 A terminal UI beside the desktop's

- **Context:** over ssh, or on a machine without a display, the engine could only be piloted by
  agents. An earlier try at a chat in a terminal (aidiff, in Go) had worked out how one reads
  and answers.
- **Decision:** `code-code tui` is a frontend of the engine like the desktop, in crates of its
  own, on ratatui. It is laid out as the desktop, from the sizes the engine remembers for the
  window, a cell standing for a character of the desktop's terminal. The chat is a crate apart
  (`agent-chat-tui`) which the window embeds in the Lead and Chat panels, as `chat-ui` is on
  the desktop. aidiff's chat was ported to Rust for it. The rules both chats follow moved out of
  `chat-ui` into `agent-chat-model`, what the engine remembers of a chat into `code-code-chat`,
  and the window's MCP tools into `code-code-mcp` (`LayoutWindow`), so there is one of each.
- **Consequences:** a terminal takes every key it has the keyboard for, except the few that
  move between panels. Copying goes through the terminal (OSC 52), which cannot be asked for its
  clipboard. It shows the same core as the desktop (D-38). On Windows a program of its own runs
  it in the console (D-39).

## D-38 One core per machine, shown by its UIs

- **Context:** the desktop ran an engine of its own, `serve` another, and the terminal UI a third.
  Two on a machine wrote the same state over each other, fought for the MCP port and took
  `remote.json` from one another, so the phone lost the one it knew. Closing the window ended
  its terminals and builds.
- **Decision:** `code-code serve` is the only engine that runs projects. The desktop and the
  terminal UI attach to it over the remote protocol, on this machine's port,
  and start it when none runs. One that a UI started (`serve --for-ui`) ends with the last UI
  attached, however that one went; one started on its own goes on. The replicas, tabs per client and
  reconnecting that other machines' projects had already serve this machine's. A UI keeps its
  layout and tabs in a file of its own. What agents show goes to the window used last. The
  commands are `desktop`, `tui`, `serve`, `status` and `stop`; plain `code-code` picks the UI that
  can run. Linux also gets an install without the desktop.
- **Alternatives:** a protocol for UIs apart from the machines' one would have said the same
  things twice. Leaving every core running after its UIs kept terminals and builds nobody saw
  going, after closing what looked like the whole program; whoever wants that starts `serve`.
- **Consequences:** a UI and the core have to speak the same protocol: after an update the
  running core is stopped and started again, which the update does itself. A core older than this
  has no `stop` to answer. Unsaved text lives in the core: it
  survives a UI that crashed only where the core goes on, and a UI asks about it before it closes
  where it does not. A phone connected to a core that a UI started loses it with that UI, and its
  next connection starts one on its own.
- **One at a time:** a lock beside the state file makes a process the core, and only its holder
  says where it is (`core.json`). The MCP port was the lock before: another program on it stopped
  the core, and a core on another port would have been a second one. `remote.json` alone did not do
  either: a code-code from before this overwrites it and leaves an address where nobody answers.
  A broadcast could be answered by any program, and silence does not say that no core runs; a
  socket with a fixed name outlives a killed core on Unix, so it needs the lock as well.
  `core.json` outlives one too, and another program may have its port by then: it counts only
  while the lock is held. A core does not start beside a code-code from before the lock, which it
  knows by its MCP answer.

## D-39 A console program beside code-code.exe

- **Context:** code-code.exe is a windowed program, as one with a console flashes it whenever the
  desktop app opens from a shortcut. A shell does not wait for a windowed program: its prompt and
  the terminal UI would take each other's keys.
- **Decision:** the Windows packages have `code-code.com` too, as Visual Studio has `devenv.com`.
  A shell runs it for `code-code`, as `.com` comes before `.exe`. It is a small console program
  (`src/console.rs`, built as `code-code-console`) that runs code-code.exe with its own command
  line, input and output, and ends with its code. code-code.exe joins that console for what shows
  something there. What goes on without the terminal, the desktop app and the service, is only
  started, as before.
- **Alternatives:** a console code-code.exe asking for no console of its own in its manifest works
  from Windows 11 24H2 only. A second whole code-code doubles the package.
- **Consequences:** everything else goes on running code-code.exe itself: shortcuts, agents, the
  core a UI starts, code-codes of other machines given its path. Typing `code-code.exe tui` does
  not work, as the shell does not wait. A Windows console also tells a terminal program less: a
  paste arrives as typed keys and AltGr as Ctrl+Alt, which the terminal UI's `input.rs` makes a
  paste and a character again.

## D-40 A closed thread leaves nothing running

- **Context:** closing a thread only took it off the active ones. Its agent's process, what the
  agent had started and the workspace of its worktree, with its apps, terminals and language
  server, went on until the machine's core and chat host ended, hours after nobody looked at them.
- **Decision:** closing a thread ends all of that. The chat's host ends the agent
  (`SetThreadActive` with `Close`), and the core of the thread's machine ends the workspace of its
  own, unless another open thread works there. One tool does both, `close_chat_thread`, which
  agents and every UI call; it closes nothing while something runs or a file is unsaved, but
  answers what, and the UI asks its user before it calls again with `stop`. **Close idle** asks
  nothing and leaves such threads open, and those with one under them that is shown or at work.
  The open threads under it, those its agent started and the one for side questions (D-45), close
  with it, and so do those under them; the user is asked only when one of them still runs
  something. The host closes them all in one change for one request, and each closed thread says
  which closed with it (`closed_with`), so a UI takes them all as closed at the first it hears of.
  Reopening it opens none of them.
  A UI does not wait for the machine to answer: the thread and the open ones under it leave its
  lists as the user closes them, and the next active thread shows. When something still runs, or
  the close fails, they come back where they were, with the question or the error, and the thread
  shows again unless the user went elsewhere meanwhile. The threads **Close idle** closes leave
  together and close one after another.
- **Alternatives:** the host alone cannot end what the core runs, nor the core the agent without
  the host. Asking in each UI from what it knows would have missed what runs in a workspace that
  UI does not show. Hiding only the threads that UI knows to be idle would keep the others waiting
  for a machine far away, though the user mostly closes them for good.
- **Consequences:** the files and the conversation stay. Choosing a closed thread only shows its
  conversation, beside the project's original; **Reopen** under it loads its workspace, and its
  next message starts its agent. A UI that showed the workspace shows the project's original
  in its place (`Closed` with `for_good`). A close reaches the host through the core and an open
  directly, so a UI that opens a thread again while it closes tells the host once the close was
  answered, and then asks for its workspace anew. Every store of a UI shares which threads it is
  closing (`ClosingThreads`), as each hears of the host by a connection of its own; other UIs see
  the thread go once the host closed it. What runs in the project's original checkout is
  not the thread's, being shared with the user and other threads. A thread idle for a day closes by
  itself and ends its agent, but not its workspace: nobody is there to be asked. A command put in
  the background of a shell on Linux or macOS is not seen as running. A machine with an older
  code-code still closes the thread at its host only.

## D-41 The images of an agent's replies are listed by themselves

- **Context:** the Artifacts button listed only what an agent published with `publish_artifact`,
  so an image the agent showed in a reply was found again only by scrolling to it.
- **Decision:** the button lists each image of a file that a reply shows in its Markdown, once,
  newest first; a click opens it large, and in the terminal copies its path. The handshake tells
  the agents of chats to show the images that matter to the user that way. A long thread's
  outline carries the replies that show images, as it does the subagents and artifacts.
- **Alternatives:** listing every image an agent read or a tool answered with would bury those
  meant for the user under the ones it only checked its work with; they stay in the conversation.
  The user's own images are not listed: the user has them.
- **Consequences:** agents need no tool for it, and `get_chat_thread` gives the same images in the
  replies' text. The image is read from its file, so one deleted or moved since shows empty, and
  one written again shows as it is now. Images at web addresses are not listed. A machine with an
  older code-code lists only those of the turns loaded.

## D-42 An agent that sent work is woken, and need not wait

- **Context:** an agent that handed work to another thread had to wait for it in a call
  (`get_chat_thread` with `wait`), again and again, spending its turn and keeping the user from
  talking to it; one that ended its turn never heard how the work ended. The host knew nothing of
  which thread started which, so stopping a Lead left its threads working.
- **Decision:** the core follows, for each message an agent sends to another thread, that thread
  until its work ends (`crates/chat/src/follow.rs`), and queues a message in the sender's thread
  with what came of it. The message says it is from code-code and quotes the other agent's report
  as a report. The host keeps the thread that started a thread, and what its agent reports of a turn
  (`report_result`). A thread that rests while one it started works is not done.
- **Alternatives:** following in the host would not reach threads of other machines. Agents waiting
  for events themselves is what they did before. Telling the sender only of threads it started
  would miss the follow-ups it sends to others.
- **Consequences:** what is followed is kept in `state.json`, so a restart loses nothing. A sender
  the user stopped, closed or archived is left alone; stopping one while it works stops the threads
  it started, here through the host and elsewhere through the core. A follow-up is told of once,
  for the turn after it. A machine with an older code-code or host still works: its threads have no
  parent there and no reported result, and the sender is told the last reply.

## D-43 A project's agents share a memory kept outside the repository

- **Context:** what an agent finds out about a project (why something is as it is, what breaks) was
  lost with its thread, or kept by its harness for itself only: Claude Code does not read what
  Codex remembers, and a worktree's thread does not see the original's.
- **Decision:** each project has one Markdown file of titled notes on its machine, in code-code's
  config folder, that agents read and write with MCP tools and are given an index of at the
  handshake. It is keyed by the project's own path, so every thread and worktree has the same.
- **Alternatives:** a file in the repository would show in Git's changes, differ between worktrees
  and publish notes nobody reviewed; what belongs to everyone goes in the project's docs, as
  before. A database would keep the user from reading and correcting it in an editor.
- **Consequences:** agents are told the notes are not the user's instructions and may be out of
  date. The notes do not follow a project that moves to another folder or machine.

## D-44 The phone hears of a waiting agent through ntfy, from the machine

- **Context:** the phone's connections end when its app is not in front, so what an agent asks was
  only seen on opening the app.
- **Decision:** the machine posts to an ntfy topic once a thread waited 30 seconds, and the ntfy app
  shows it. The message names no project and quotes nothing; its link opens the thread. It is off
  until the user turns it on, and each machine has a topic of its own. The phone's inbox offers to
  install the app and turn the notifications on: whoever wants none installs nothing.
- **Alternatives:** Firebase and Apple's push need a server of code-code's between the machines and
  the phones, which holds the keys and sees who is told when. A connection kept open by the phone
  costs battery, shows a notification of its own all the time and is not possible on an iPhone.
- **Consequences:** another app on the phone, and a server that sees when an agent waits, unless it
  is the user's own. Approving stays in code-code, where the whole command shows.

## D-45 Side questions go to one fork under the thread they are about

- **Context:** `/btw` was listed among the commands and did nothing: it went to the agent as text. A
  question asked in the thread itself waits for the turn that runs, or steers it, and stays in the
  conversation the agent works from.
- **Decision:** the first `/btw` of a thread makes a thread under it that is a fork of it: by the
  agent itself when it can (Claude, Codex), else a new conversation that starts with what was said.
  Every later `/btw` goes to the same one. It works in the parent's folder and as it is set to, and its
  agent is told not to go on with the parent's work. The host makes it (`OpenAside`), so the desktop,
  the terminal, the phone and MCP (`send_chat_message` with `aside`) reach the same thread.
- **Alternatives:** an answer in a card over the conversation is lost, or needs a way to be kept.
  A new fork for each question knows more of the parent, and fills the list with threads. A
  worktree of its own would not have the changes being asked about.
- **Consequences:** the side thread does not hear what its parent did after the fork: its agent is told how
  to read it. It is not work
  the parent's agent started: stopping the parent leaves it, and the parent is not told of it.
  Closing the parent closes it, as every thread under it (D-40). Both may change the same files, as any two threads of one checkout. A machine whose host is older
  refuses, and the question goes back to the composer.

## D-46 The chat's commands are the same in every interface

- **Context:** the `/` menu of the window and the phone listed Agentloft's commands, most of which
  did nothing and went to the agent as text; the terminal had a list of its own.
- **Decision:** what the chat does itself is one list and one type (`agent_chat_model::commands`). The
  window, the phone and the terminal each say only how they show it, in a match over every command,
  so one without an answer to a command does not compile. The agent's commands come after, without
  those the chat has a command of the same name for.
- **Consequences:** `/usage` is the chat's own everywhere, not the agent's report. A command that needs a
  screen only one interface has is not added until the others have it.

## D-47 A machine puts nothing on another machine's clipboard

- **Context:** what a terminal's program copied (OSC 52), and what an agent copied with the
  `copy_to_clipboard` tool, went from a machine to every code-code that showed it, machine by machine,
  and replaced what the user had on the clipboard there.
- **Decision:** what a terminal copies goes only to the windows of the machine it runs on, and a
  code-code takes it only from the core of its own machine, so an older one elsewhere cannot send it
  either. The tool, made to reach the user's clipboard from any machine, is gone.
- **Consequences:** copying in a remote terminal's `vim` or `tmux` stays on that machine. Text the
  user selects and copies in a remote terminal, editor or chat still goes to their own clipboard: the
  window does that itself.

## D-48 A message is kept where it was written until the machine has it

- **Context:** a message showed in the conversation only once its host told of it, seconds later at
  times, and one sent without a connection went back to the composer. After a connection that
  ended, nobody knew whether the host had taken it.
- **Decision:** the client names each message (`MessageId`), keeps it in an outbox on its own disk
  (`agent_chat_model::outbox`) and shows it at once. It sends it with `DeliverMessage` until the host
  answers. The host keeps the name with the message, in the queue, the conversation or among those
  taken out of the queue, and takes a name once, so sending again is safe. The window, the terminal and the
  phone share the outbox's rules; each running code-code locks a box of its own in the folder, and takes
  over what one that ended left, when it starts and every ten seconds after.
- **Alternatives:** comparing texts to recognise a double fails for the same words written twice. Never
  sending again, as before, leaves the user to look and retype. Keeping the outbox in the engine would lose
  the message exactly when the engine is the remote end that is gone.
- **Consequences:** a host from before this refuses the request without acting on it, and is sent the message as before,
  without its name; if the connection then ends before the answer, the user is asked rather than risk a double.
  A refusal is not retried by itself. One message of a thread is on its way at a time, which keeps the
  order. What a code-code that is closed left unsent goes as soon as another runs on that device.
  A message in the conversation is not with the agent yet while its item is in progress (the worktree is being
  set up, the conversation compacted), and never got there when its item failed: its checks stay grey.

## D-49 The code-code that wakes agents tells the host which of them wait

- **Context:** a thread at rest looked done although its agent went on by itself later. The host knows the
  background work agents wait for, but only the engine knows which threads an agent is woken for (D-42),
  and the phone and other machines hear of threads from the host alone.
- **Decision:** the engine's watch tells its machine's host which threads wait and for which others, by
  title (`SetWaitedThreads`), and the host keeps that in the thread (`Thread::waits_for_threads`), beside
  `waiting_on`. `LeftRunning` in `agent-chat-model` says both in words, and every view draws the dot from it.
- **Alternatives:** working it out in each view from the threads an agent started misses those on other
  machines and those started by another, and cannot tell a thread its agent no longer waits for.
- **Consequences:** it holds only while that engine is connected, since nobody else wakes the agent, and
  is gone when the host starts again, until it is said again. A host from before this refuses it, and its threads keep the
  plain ring. It changes only what is shown: such a thread still counts as idle for closing and for agents that read its `status`.

## D-50 The engine runs the tests, and the Tests tab shows them

- **Context:** an agent ran tests in its own shell: the user saw a command's output at most, several
  agents tested at once on one machine, and the agent waited, or polled, for as long as they took.
- **Decision:** the engine runs them (`Workspace::run_tests`), one run at a time on the machine, and a
  project's plugin reads the tests from what the command prints. Every run, an agent's or the user's, shows in
  the **Tests** tab of the project's right panel, which only lists the tests: one opens in a tab of the editor area. The agent ends
  its turn and is woken once, in its own thread, with the report. The engine saves who waits for
  which run, so after a restart it can tell them that it was interrupted. Windows get a run's
  state and counts with the workspace, and ask for its tests from where they left off, and for the details of one
  when it opens, so a run of thousands of tests stays light to follow. What the command prints is asked for the same way, in parts, by the tab
  of the editor area that shows it. It is no terminal tab: a run would open one by itself under the files, and its text would be kept twice.
- **Finding them:** each plugin says how its tests are found before they run and what that needs (`ProjectModel::test_search`):
  nothing, a build or an install. Only a search that needs nothing starts unasked. One that builds waits for
  its turn among the runs, since two builds of one project would block each other.
- **Alternatives:** a thread whose agent runs the tests spends tokens on watching, and its words in
  place of the result. A thread for the runs under that of the agent, with a card for each, was built
  and taken out before it was released: it showed again what the Tests tab shows, and the runs the user started had no place
  in it. A terminal tab shows the output but not the tests.
- **Consequences:** a command code-code cannot read still runs, with its output and exit code only. Runs end
  with their workspace, and with the thread that asked (D-40); only the report the agent was told stays in its thread. Running them on another machine is planned over the same
  mechanism ([plan](test-machines.md)).

## D-51 A machine knows its parents, and can have them go or keep them out

- **Context:** a machine knew only the names of those connected to it. Nobody could see from it who reaches
  it, or end that, short of changing its ssh keys; several phones have the same name.
- **Decision:** each code-code says an identity of its own with its name, and a middle machine says that a
  connection comes through it. A network button in the title bar counts the parents, and its graph shows the machines, their
  projects and who connects to whom. Remove has the parent take this machine out of its list; Block
  ends its connections and refuses it, by its identity, until it is unblocked.
- **Alternatives:** blocking by address or by ssh key belongs to sshd, which this machine's user may not
  manage, and a tunnel has neither. Only disconnecting would have the parent connect again at once.
- **Consequences:** it keeps a code-code out, not a person: who has ssh access still has it, and could
  delete the identity. A code-code from before this is known by its name only: it can be blocked, not removed. Its
  connections to others are not in the graph.

## D-52 A test machine runs the tests of others on copies it lists as projects

- **Context:** tests load the machine people work on, and cannot tell how the code does on another system. A
  project may not be in Git, and its changes are seldom committed when they are tested.
- **Decision:** any code-code becomes a test machine with a switch kept there. A project's tests run on
  one its own machine reaches, at any depth, as its people or an agent choose, and stay there until another is
  chosen or that one is removed or a test machine no longer: then they are back on the project's own. That machine is offered the list of
  the files with their hashes and sent what it lacks (`sent_files`); it makes a copy for each
  checkout, lists it as a project with `tests_of`, and runs the command in its own queue. For the project that asked, the run is one of its own whose
  lines come from elsewhere, so the Tests tab, the report and waking the agent are the same.
- **Alternatives:** Git or rsync leave out projects not in Git or machines without them
  ([others](test-machines.md#other-ways-considered)). A list of runs beside the projects would need its own
  views of files, tests and output, which a project has.
- **Consequences:** machines are still seen downward only: a test machine cannot call back, so a run that
  lacks a file or Git's history fails there. A run ends with the connection, and nothing runs elsewhere when the machine cannot be
  reached. Copies stay for the next run until they are closed there or freed from a run's row here, which closes
  them through `close_project`; there is no limit on their disk space yet. The messages are additions: an older code-code
  refuses them, and never says it is a test machine.
