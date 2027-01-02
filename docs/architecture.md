# Architecture

## Overview

code-code is a headless engine with frontends. The engine (`code-code-core`) holds every
project, document, terminal, build, run and debug session, and knows nothing about how they are
shown. Three frontends drive it, all through the same methods:

- the **desktop app** (`code-code-gui`): a window that shows the engine and passes what the
  user does on to it;
- the **terminal UI** (`code-code-tui`): the same window laid out in a terminal;
- the **MCP server** (`code-code-mcp`): tools coding agents call over HTTP or stdio.

One engine runs per machine (D-38): the core, `code-code serve`, with the MCP server and no
window. The desktop (`code-code desktop`) and the terminal UI (`code-code tui`, D-37) are
processes of their own that show it over the protocol machines speak to each other, as the phone
does, and start it when none runs. One that a UI started ends with the last UI.

A project can also run in another machine's code-code (D-16), added as a machine (D-18). A
remote plugin gives the local engine a replica of that workspace. Both machines edit the same
buffers and keep their own file tabs. Each machine also has its Lead: a
chat, in no project, with the coding agents leading the work there, in its home folder; they
run in agent-chat's host on that machine, reached through the remote connection (D-20, D-21).

```mermaid
graph TD
    Main[code-code: main.rs] -->|desktop| Gui[code-code-gui]
    Main -->|tui| Tui[code-code-tui]
    Main -->|serve, the core| Mcp[code-code-mcp]
    Gui -->|a thin engine of replicas| Ui[code-code-remote]
    Tui -->|a thin engine of replicas| Ui
    Ui -->|its port on this machine| Mcp
    Agent[Coding agent] -->|HTTP or stdio bridge| Mcp
    Mcp --> Core[code-code-core]
    Main -->|registers at start| Plugins[Plugins: .NET, Node.js, Go, Rust, SQL, remote]
    Plugins --> Core
    Plugins -->|ssh -W to its port, or code-code --remote-stdio| Other[code-code on another machine]
    Core --> Ide[Ide: project list, active project]
    Ide --> WS1[Workspace: project A]
    Ide --> WS2[Workspace: project B]
    WS1 --> Docs[Documents]
    WS1 --> Terms[Terminals]
    WS1 --> Model[ProjectModel from its plugin]
    WS1 --> Debug[Debugger, language server]
    Terms --> PTY[alacritty_terminal + ConPTY]
    PTY --> Dotnet[build / run commands of the plugin, shell]
```

## Crates

The workspace shares file storage, remote messages and views across clients.

| Crate | Responsibility |
| --- | --- |
| `crates/storage` (`code-code-storage`) | Writes to a unique temporary file in the same directory before replacing a document or private settings file. The watcher skips these files. |
| `crates/remote-protocol` (`code-code-remote-protocol`) | What two code-codes say to each other, shared by the desktop's plugin and the phone: the messages (`messages.rs`), what a client can ask and what each answer holds (`calls.rs`), a workspace as it travels (`workspace.rs`, with the deltas of texts in `text.rs` and of terminal screens in `screen.rs`), framing and JSON (`codec.rs`, `wire.rs`), paged file reads (`files.rs`), the protocol's version and what each one added (`version.rs`), and finding a running code-code over ssh (`endpoint.rs`, `shell.rs`). |
| `crates/document-ui` | Source editor defaults, preview state, Markdown links and inline images, SVG rendering and image display. Desktop and phone supply workspace access, navigation and controls. |
| `crates/view-ui` (`code-code-view-ui`) | What a project's plugin shows, drawn the same on the desktop and the phone, for a mouse or a finger (`pointer.rs`): a grid of rows, edited and applied, or text (`view.rs`, from the state its `ViewSource` keeps; `view/selection.rs` is what is selected in it, `view/paste.rs` what pasting there changes), the tabs of a run's results (`results.rs`), a grid written to a file (`export.rs`), the icons of a tree (`icons.rs`), the graph of the machines and of who connects to them (`network/`: `graph.rs` is each machine once, `layout.rs` where the circles are until they are moved, `view.rs` draws and drags them, and has a parent's menu), and the tabs, buttons and colors they share with the desktop's window. |
| `crates/remote-client` (`code-code-remote-client`) | A client of another machine's engine that runs none of its own, the phone's: the connection and its requests (`session.rs`), what it watches (`session/watches.rs`), its chats (`chat.rs`) and SSH from inside the app (`ssh.rs`). |
| `crates/form-ui` | GPUI controls and editing state for plugin forms. The engine owns field definitions and conditional validation. Desktop and phone choose the layout. |
| `crates/touch-kit` and `crates/terminal-ui` | Shared touch controls, image format detection for files and chat, and terminal views. |
| `mobile/rust` | The phone client and its desktop preview. It uses the remote client and embeds the same chat as the desktop. |
| `crates/agent-chat/protocol` (`loft-protocol`) | What the chat's host and its clients say to each other: Agentloft's protocol, copied so a long thread's outline carries the subagents and artifacts of the turns it leaves out. Agentloft's crates take it in place of theirs. |
| `crates/agent-chat/harness` (`loft-harness`) | What the agents' adapters (`harness-claude`, `harness-codex`, `harness-acp`) have in common: Agentloft's harness interface, copied so they say what each background task is and stop one. |
| `crates/agent-chat/core` (`agent-chat-core`) | The chat's host, taken from Agentloft: the threads and their agents (Claude Code, Codex, ACP agents), in a store of its own. No UI. |
| `crates/agent-chat/host` (`agent-chat-host`) | The program that runs `agent-chat-core` on a machine, serving its clients on a local socket, or one over stdin and stdout (`bridge`), which code-code starts. |
| `crates/agent-chat/connect` (`agent-chat-connect`) | How the chat's client reaches a host: its socket, or a `Link` code-code gives it. |
| `crates/agent-chat/chat-ui` (`agent-chat-ui`) | The chat's view on GPUI Kit (`ChatView`) and its store, the host's client. |
| `crates/agent-chat/chat-model` (`agent-chat-model`) | The rules of the chat that draw nothing, shared by its views: which threads are active and how their dots stand, whose threads a chat lists and how it makes them, what a row says of a tool, completion, recall, and the outbox of messages the host has not confirmed (`outbox.rs`, D-48). |
| `crates/agent-chat/chat-tui` (`agent-chat-tui`) | The chat's view in a terminal (`Chat`) and its store, the host's client. Like `chat-ui` it knows nothing of projects or panels: it draws in the area it is given and asks whoever shows it for the rest (`StoreEvent`). |
| `crates/tui-kit` (`code-code-tui-kit`) | What both the terminal window and its chat are drawn with: a painter that remembers what a click on each place does, lists, text fields, an editing buffer, Markdown, highlighting, and the desktop's colors. |
| `crates/checkout` (`code-code-checkout`) | A shared OS lock per Git checkout for agent turns and an exclusive one for branch changes. Both the engine and the chat host use it independently. |
| `crates/core` (`code-code-core`) | The engine. No UI dependency: it compiles and runs without a display. |
| `crates/mcp` (`code-code-mcp`) | The MCP server and its tools, over the engine. |
| `crates/gui` (`code-code-gui`) | The desktop app on GPUI Kit: views of the engine's state. |
| `crates/tui` (`code-code-tui`) | The terminal UI on ratatui: the loop that waits, handles and draws (`app/`), what the user types, clicks and pastes, the same from a Windows console (`input.rs`), where the panels are (`layout.rs`, in the desktop's sizes), the panels (`panels/`), the documents (`documents/`), the menus, palettes and questions (`overlays/`), the bars (`bars/`) and the chats in their panels (`chats/`). |
| `crates/chat` (`code-code-chat`) | The projects' chats with coding agents, on the chat's crates (`crates/agent-chat`, taken from Agentloft): `runtime.rs` (the tokio runtime agent-chat's client needs, apart from the engine's), `link.rs` (`Opener`, which reaches a machine's `agent-chat-host` through the engine, and the stream a client talks over), `threads.rs` and `control.rs` (what the MCP tools do with a project's threads: list, send, read, wait, stop; and what else the Chat panel does with one: its model and permissions, its queue, answering its requests), `bindings.rs` (where a thread works, in the engine's terms), `branches.rs` (switching the branch of the folder a thread works in, for the user or for its own agent at work), `follow.rs` and `standing.rs` (waking an agent when the work it sent to another thread ends or needs an answer, D-42), `test_runs.rs` (running tests for a thread's agent and waking it with the report, D-50), `waiting.rs` (which threads waited long enough to tell the phone, D-44), `kept.rs` (what the engine remembers of a chat) and `shown.rs` (where the thread a chat shows works), both used by the desktop and the terminal. |
| `crates/plugins/dotnet` (`code-code-dotnet`) | The .NET plugin: solutions, `dotnet build` / `dotnet run` / `dotnet test`, netcoredbg, Roslyn. |
| `crates/plugins/nodejs` (`code-code-nodejs`) | The Node.js plugin: `package.json` scripts, npm/pnpm/yarn/bun, the tests of Jest, Vitest, Mocha and `node --test`, js-debug, TypeScript's language server. |
| `crates/plugins/go` (`code-code-go`) | The Go plugin: modules and their `main` packages, `go build`, `go test`, Delve, gopls. |
| `crates/plugins/rust` (`code-code-rust`) | The Rust plugin: Cargo packages and workspaces (`cargo metadata`), their binaries and examples, `cargo build`, `cargo test`, CodeLLDB, rust-analyzer. |
| `crates/plugins/remote` (`code-code-remote`) | The remote plugin for another machine's code-code, over ssh: the palette steps that add one (`flow.rs`), reaching it (`connect.rs`, `transport.rs`, `askpass.rs`), its connection and the workspaces shown through it (`hosts.rs`, `host.rs`, `host/`, `machine.rs`), the copy of a remote workspace (`workspace.rs`, `replica.rs`, `replica/`), its ports brought here (`forward.rs`), serving this engine's projects to other machines (`server/`, `relay.rs`) and telling them, and this machine's own UIs, how busy this one is (`server/load.rs`, every 30 s to each connection that asked, and at once when it asks again; once for `list_machines`), its MCP tools (`tools.rs`). |
| `crates/plugins/sql` (`code-code-sql-plugin`) | The SQL Server plugin: a PostgreSQL or SQL Server server as a project added from a form (`settings.rs`: its folder in code-code's configuration folder, the password apart), its connections per database (`session.rs`), the database tree (`tree.rs`) and its actions (`actions.rs`: Select Top, Edit Top, Design, Script as...), query results (`results.rs`), editing rows (`editing.rs`) and a table's design (`design.rs`), autocomplete (`completion.rs`), and its database drivers (`drivers/`): a `Connection` to a PostgreSQL (tokio-postgres) or SQL Server (tiberius-ng) database on a tokio runtime of its own (`runtime.rs`), its catalog (`schema.rs`), running scripts and their results (`results.rs`, `values.rs`), splitting a script into statements or batches (`script.rs`), quoting and literals per engine (`dialect.rs`), the statements that edit a table's rows (`edit.rs`). |
| `code-code` (`src/main.rs`) | The binary: its commands (`command_line.rs`) open a UI or run the core (`serve`, with `status` and `stop`: `service.rs`), plus `--dump <solution>` (parser diagnostic), `--mcp-stdio` (MCP bridge), `context` (the user's editor context as JSON, for agents' hooks) and the hidden `--remote-stdio` (the remote plugin's relay, run by ssh). On Windows a shell runs the small console program beside it instead (`console.rs`, D-39). |

### The engine (`crates/core/src`)

| Module | Responsibility |
| --- | --- |
| `runtime.rs` | Where the engine runs: a single-threaded executor (`spawn`), a thread pool for blocking work (`background`), and `Model` / `WeakModel`, the shared state tasks update between their awaits. The desktop app drives it from its UI loop, the service with `block_on`. |
| `events.rs` | `Event`s the engine queues for its frontends (`ProjectsChanged`, `WorkspaceChanged`, `TerminalChanged`, `DiskChanged`, `OpenUrl`, clipboard requests, `Ask` with a `Question` only the user can answer, `Error` for a failure the user should know of), and the ids of workspaces, documents, terminals and frontends (`FrontendId`). |
| `handle.rs` | `WorkspaceHandle`: a workspace as frontends hold it, this engine's or a remote one; `read()` gives its `WorkspaceState`, `send()` applies a `Command`. |
| `ide/` | `Ide`, the engine's root: the projects and machines listed, and what shows. See below. |
| `workspace/` | `Workspace`, one project's state. See below. |
| `plugin/` | What a project plugin provides. See below. |
| `project.rs` | `Project`: what a workspace has open, its kind and its `ProjectModel`. |
| `state/` | `AppState`, persisted as JSON, shared by the `Ide` and all workspaces: the lists (`mod.rs`), the window (`window.rs`), each project's session (`sessions.rs`) and its chats (`chats.rs`). |
| `chat.rs`, `kept_chats.rs`, `artifacts.rs` | The chats with coding agents: `ChatLink`, the frames between a chat and agent-chat's host, and `open_here`, which starts `agent-chat-host bridge` on this machine (found beside code-code, else on the `PATH`); what a program showing chats keeps of each between sessions (the desktop and the phone alike); the web pages agents publish, kept by version. |
| `debugger/` | A debug adapter over the Debug Adapter Protocol, started from the plugin's `DebugLaunch`: `adapter.rs` (starting it over stdio, or as a TCP server with `AdapterServer`), `client.rs` (`DapClient`: one session, its requests, events and the adapter's own requests), `types.rs`, `breakpoints.rs` (line breakpoints and how they follow edits), `inspect.rs` (variables and evaluation). |
| `language_server/` | A language server over the Language Server Protocol, described by the plugin's `LanguageServerSpec`: `client.rs` (`LspClient`), `server.rs` (`LanguageServer`), `symbols.rs` (a document's symbols, the project's symbols by name, hover), `refactoring.rs` (renames and code actions), `positions.rs` (paths, URIs, UTF-16 columns), `progress.rs` (the work a server reports doing, such as indexing), `diagnostics.rs` (the problems it finds in the code, per file: those it reports and those it answers when asked). |
| `framing.rs` | Messages framed by a `Content-Length` header, as the debugger and the language server send them, and `Connection`, which the clients of both share: the two threads that move the messages, and the requests waiting for their answer. |
| `terminal/` | `Terminal`: a pseudo-terminal running a shell or command (or an output-only one for an app under the debugger), its grid, scrollback, exit and output text. `input.rs` sends a command or raw input to the process a terminal runs; `palette.rs` holds the terminal colors; `screen.rs` is `TerminalScreen`, what a terminal shows as lines of colored runs, which frontends draw; `selection.rs` selects its text, from a pointer or by lines of output, and reads what is selected. |
| `explorer.rs` | `Node`s of the explorer tree and their ids, and the scan of a folder project's files; plugins scan their own projects. |
| `search.rs`, `fuzzy.rs` | Find in Files over a project's files, and the fuzzy matching of Go to File. |
| `document.rs` | Loads and saves files, preserving BOM and line endings; maps file extensions to highlighting languages. |
| `git.rs`, `git/revert.rs` | Everything that runs `git`: branch, status, diff, worktrees, switching; and reverting changes, a batch checked whole before anything is written. |
| `sent_files/` | The files of a checkout on their way to a test machine: the list of them by hash (`listing.rs`), and the copies it makes of them there, each file's contents kept once (`copies.rs`) (D-52). |
| `paths.rs`, `machine_name.rs`, `process.rs` | Path comparison and display, the folder of a project path, code-code's configuration folder, a program's name on this system and finding it on the `PATH`; the names of machines reached through others (`workpc/buildbox`); starting a program without a console window, and `ProcessTree`, which kills a process with everything it started. |
| `install.rs` | What plugins install their tools with: a tool's folder per version in local app data, finding a tool or installing it once (`find_or_install`), filling a folder beside its place and renaming it when complete (`install_into`), downloading and unpacking a release, running an installer quietly. |
| `update.rs` | Whether a newer code-code has been released: the repository's latest GitHub release (asked for with `curl`, like the tools' downloads), compared with this build's version. On Windows it also downloads the release's installer and checks its digest. |
| `agent_instructions.rs` | The user's suggestions for coding agents: `agent-instructions.md` in code-code's config folder, empty until the user writes it; an unchanged copy of the default earlier versions wrote is retired (D-35). |
| `project_memory.rs` | The memory a project's agents share: notes by title in a Markdown file per project, in `project-memory` of code-code's config folder (D-43). |
| `phone_notifications.rs` | Telling the user's phone that an agent waits: the settings beside the state, the message posted to an ntfy topic with `curl`, and the links that open a thread in code-code and the topic in the ntfy app on the phone (D-44). |
| `testing.rs` | What the tests of the engine and of the crates on it share (the `fixture` feature): folders of their own, Git, and a project of another machine that runs nothing. |

#### The `Ide` (`ide/`)

A project is named by a `ProjectRef` (its machine and path), which stays true while the list
changes; `Ide::index_of` finds where it is in the list now.

| File | Responsibility |
| --- | --- |
| `mod.rs` | `Ide`: the project list, lazy loading, opening (`Opened`: where the project is, and whether that added it), closing, the start page's workspace, shutdown. |
| `entries.rs` | `ProjectEntry`, `ProjectRef` and `MachineEntry`: what the lists hold. |
| `attached.rs` | A UI's `Ide`, which shows the core running on this machine: starting or reaching it, opening projects there, keeping its list in the core's order, and leaving it when the UI quits, with what is lost then. |
| `clients.rs` | In the core: the clients connected to it, each as the computer or phone it said it is, and those it keeps out. |
| `windows.rs` | In the core: the UIs attached to it, which one the user used last, and ending with the last of them when a UI started it. |
| `selection.rs` | What shows: a project, one of its workspaces and the thread of its chat that works in it. Everything that changes what shows goes through here. |
| `project_paths.rs` | Finding a project by its `ProjectRef`, by path, name or branch, or the one holding a path. |
| `machines.rs` | The other machines added, whose Lead shows, and keeping the list in step with the projects each has open and the machines each added. |
| `forms.rs` | Projects a plugin makes from a form (a SQL server), here or on a machine added here. |
| `thread_workspaces.rs` | The workspace a chat thread works in, opened as its project's child and never listed (`ThreadBinding`, from the chat's host: the original's, a worktree of the thread's own, or a model its plugin made for it; a remote project's as a copy attached with `AttachThread`). `Ide::resolve_workspace` finds or opens it for an exact project, thread and revision of where the thread works, without showing it. |
| `thread_workspaces/registry.rs` | Which workspace each thread of a project works in, by `WorkspaceKey`: the original, a mapped checkout two threads share, a plugin's instance of one thread, or a remote destination. A remote copy is retargeted to the newest thread still working there. |
| `chat.rs`, `chat_memory.rs` | Opening a chat on the machine a project is on: here, or inside the connection to that machine; and what is remembered of the chats between sessions. |
| `following.rs` | Which threads agents follow after sending them work, which test runs they wait for, and which machines' threads are watched for it. |
| `memory.rs` | Where a project's memory is, asked of the machine the project is on. |
| `worktrees.rs`, `checkouts.rs` | Switching a project to another Git worktree; saving every editor of a checkout before its branch switches, and reloading them after. |
| `close.rs` | What a project would lose before it closes (`ProjectReview`: here, on its machine, or a copy of a remote one), and closing it as the person answered, refusing an answer about documents that changed since. |
| `close_thread.rs` | What would end with the workspace of its own that a chat thread works in (`workspace/work.rs` reads it: apps, the build, commands in its shells, unsaved files), and ending it once the thread closed. |
| `test_machine.rs` | Whether a machine runs the tests of those that reach it, which one a project's tests run on, and reaching that one (D-52). |
| `sent_tests.rs` | On a test machine: the tests other machines send, each on a copy of their files listed as a project (`ProjectEntry::tests_of`) until it is closed. |
| `dependencies.rs` | Installs each plugin's missing tools while one of its projects is listed. |
| `activity.rs` | What happens in the projects (builds, apps, the debugger, saves, branches; and the chat's threads, which `crates/chat` logs), found by comparing each workspace before and after it changes, for agents that wait for it. |
| `window.rs`, `projects_view.rs` | What is remembered of the window: which panels show and what is in them, and how the Projects panel shows the list. |

#### A workspace (`workspace/`)

`mod.rs` holds the struct, focus requests and persistence; each concern has its file.

| File | Responsibility |
| --- | --- |
| `state.rs`, `command.rs` | `WorkspaceState`, the read API frontends use, which a remote replica implements too; `Command`, `Reply` and `Workspace::apply`, every change a frontend asks for. |
| `documents.rs`, `documents/` | The open documents: opening, saving, closing and reloading them. `model.rs` is one document, `diffs.rs` the tabs of git changes. |
| `frontends.rs` | What each frontend has of its own (its editors, tabs and carets) over the buffers all share. |
| `navigation.rs` | Back and forward. |
| `run.rs` | The build/run state machine. |
| `test_runs/` | The project's test runs (D-50): the machine's queue and carrying one out here (`mod.rs`), or on a test machine (`there.rs`), how each stands (`report.rs`), finding the tests (`search.rs`). |
| `debug.rs`, `debug/` | The apps under the debugger: their events and stepping. `control.rs` is debugging as callers drive and read it, `view.rs` the Debug tab's call stack, locals and watch rows, `watches.rs` and `breakpoints.rs` what the user set. |
| `code_intelligence.rs`, `code_intelligence/` | The project's language server, Go to Definition, references and their counts. `symbols.rs`: a file's outline, hover and the project's symbols; `symbol_edits.rs`: reading and changing a declaration by its name; `refactoring.rs`: renames and code actions; `live_diagnostics.rs`: the problems found in the code now, and keeping the server told of what changes on the disk. |
| `listing.rs`, `watch.rs` | The project's files as the explorer lists them, scanned as a whole or reconciled with a small change on the disk; the file watcher. |
| `files.rs`, `find.rs`, `git.rs` | Renaming, creating, copying, moving and deleting files; searching their text; the workspace's branch and changes. |
| `terminals.rs`, `bottom_panel.rs`, `tab_list.rs` | Terminal tabs, the Debug tab and the plugin's view tabs, and what callers do with them; the model behind both strips of tabs. |
| `project_actions.rs`, `plugin_views.rs` | What the plugin adds: explorer row actions and MCP tools; its tree, its scratch texts that run in a context, its views and their grids' edits, and applying the effects it answers with. |

#### Project plugins (`plugin/`)

| File | Responsibility |
| --- | --- |
| `mod.rs` | `ProjectPlugin` (its kind, "Open" label, icon, which files it claims, the tools it needs, its MCP tools), `ProjectModel` (one open project: explorer scan, watched folders, saved settings, run menu, build and start plans, diagnostics, terminal environment, explorer row actions, language server, MCP status and tools), and `ToolInstall`, the install of whichever of a plugin's tools are missing. |
| `registry.rs` | `Plugins`: the plugins of the app, found by the kind of project they open. |
| `run.rs`, `diagnostics.rs` | The plans and menus a model answers with (`RunMenu`, `BuildPlan`, `StartPlan`, `App`, `CommandLine`, `DebugSetup`, `DebugLaunch`, `Diagnostic`), and what plugins share of them: the Debug/Release `Configuration`, `ProgramChoice` (what starts and how it is built, kept in the project's settings), and the pieces compilers' messages share. |
| `folder.rs`, `make.rs` | `FolderProject`, the built-in model of a plain folder, and `ProjectFolder`, a folder opened as a project; the Make targets that run beside what any model runs. |
| `discovery.rs` | Which folders of the Explorer listing hold a project, by the plugins' manifest names and extensions, indexed once per registry. Remote desktops read the matches from `RowInfo` and the phone from `list_files`. |
| `maker.rs`, `data.rs`, `view.rs`, `export.rs` | Projects made from a form rather than files (D-27): `ProjectMaker`, the plugin's side of the form; `DataModel`, the model's side of a tree in place of the files, texts that run and grids of rows; the data every frontend draws the same way (`Form`, `TreeItem`, `View`, `Grid`, `Completion`, `Effect`); a grid written out as a file. |
| `thread_workspace.rs` | What a new chat thread of the project can work in: the choices a plugin offers and setting one up. |
| `remote.rs` | `RemotePlugin` (its Add Machine entry and `Flow`, restoring machines and projects, MCP tools, serving other machines), `RemoteMachine` (its projects as they change, its home folder for its Lead's chat, opening, making and closing projects there), `RemoteWorkspace` (a workspace running elsewhere), `Found` and `RemotePlugins`. |
| `test_machine.rs` | What a test machine is asked and what is heard of it: `OfferedTests`, `TestsThere`, `SentTests`, `TestsHeard`; and `TestsOf`, whose project a copy is of. |
| `icons.rs` | The icon and color a kind of project is drawn with, also where its plugin isn't (the phone). |

### The MCP server (`crates/mcp/src`)

| Module | Responsibility |
| --- | --- |
| `lib.rs` | `serve`: starts the server and runs each tool call as a task on the engine's thread. `agent_tools`: the same tools, for the remote plugins that serve them to other machines. |
| `server.rs`, `protocol.rs`, `bridge.rs`, `caller.rs` | Streamable HTTP on `127.0.0.1`, JSON-RPC messages, the stdio bridge and the `context` command, and which project an agent on the bridge works for. |
| `pages.rs` | The artifacts' pages, served to the user's browser. |
| `tools/mod.rs`, `tools/class.rs` | `Tool`, the list of the server's tools (a tool's name is its variant's in snake_case), and what `tools/list` answers; the `Class` of each tool: what it acts on (`Scope`), what it needs of a project (`Feature`) and whether it only changes what the window shows. |
| `tools/definitions.rs`, `tools/schema.rs`, `tools/defaults.rs` | Each tool's title, description and input schema; the arguments several tools share; what an argument is when a call leaves it out, named once for the schema and the handler. |
| `tools/args.rs`, `tools/id.rs`, `tools/plugin.rs` | `ToolArgs`, the arguments of a call; `ToolId`, which tool a call is for (the server's, a plugin's or the window's); `PluginTool`, a tool a plugin adds. |
| `window.rs`, `layout.rs` | The tools of the windows attached to the engine, listed as UI tools and run in the window used last that has them; what the desktop and the terminal UI answer them with (`LayoutWindow`). |
| `handlers/mod.rs` | The dispatch: the handler of each tool, and what a call does before and after it. |
| `handlers/target.rs` | What a call acts on, by the tool's `Scope` and who asks (`Asker`: a thread's agent, told by the chat's host which project and workspace its thread works in, or a client that is no thread's): the project it names, the one holding its `path`, the Lead (only the chat tools and `wait_for_events` take it), or, for a thread's agent that names none, the workspace its thread works in whatever the IDE shows. A path outside that workspace is refused before anything changes. |
| `handlers/following.rs` | What a call by a thread's agent does to the threads it follows (D-42). |
| `handlers/remote_calls.rs` | The tools as other machines call them. A call that names a `machine` is forwarded to that machine, and a call for a remote project to where it runs. |
| `handlers/` | The handlers, grouped by what they act on: `projects.rs`, `files.rs`, `editing.rs` (a file's text, through its editor tab), `explorer.rs` (the tree, row actions, search), `git.rs`, `symbols.rs`, `refactoring.rs`, `diagnostics.rs`, `run.rs`, `debugging.rs`, `terminals.rs`, `views.rs` (a plugin's tree, queries and grids), `chat.rs` (a project's threads, or the Lead's), `artifacts.rs`, `activity.rs` (waiting for events, the user's editor context), `memory.rs` (a project's memory), `instructions.rs`. A call that waits (a build, a pause) polls the engine with `wait_until`. |
| `reports.rs` | The JSON the tools answer with, read from the engine's state. |

### The desktop app (`crates/gui/src`)

| Module | Responsibility |
| --- | --- |
| `lib.rs` | `run`: theme, key bindings, the window, and driving the engine's runtime from the UI loop; `init`, all of it but the window, is what the window's tests start from too. |
| `theme.rs` | The Visual Studio dark theme and the app's named colors. |
| `updates.rs` | Checking for a newer release at startup, every few hours and from ☰ > Check for Updates; what was found, which the status bar shows. Nothing is downloaded until the user asks for the update. |
| `shell/` | `Shell`, the window's root. See below. |
| `workspace/` | `WorkspaceView`, one engine workspace. See below. |
| `panels/` | Self-contained panels: `search.rs` (Find in Files), `changes.rs` (git changes), `tests.rs` (the project's tests and their runs; `tests/controls.rs` is its top, with the command and what finds and runs them, `tests/tree.rs` the tests found together with those of a run), `debug.rs` (draws the workspace's Debug tab state and passes clicks back), `find_bar.rs` (a document's find and replace bar, above its editor). |
| `network.rs` | The network's button in the title bar and its popup: what this machine knows of the machines, for the graph `crates/view-ui` draws. |
| `palettes/` | What the palettes list, each a `PaletteDelegate`: `quick_open.rs` (Go to File), `commands.rs` (Ctrl+Shift+P), `references.rs`, `implementations.rs`, `flow.rs` (a remote plugin's steps), `question.rs` (a plugin's question, such as ssh's password: the palette without a list, typed hidden for a secret). |
| `terminal/` | `TerminalView`: draws a terminal's `TerminalScreen` and sends it keys, mouse reports (`mouse.rs`) and its size as `Command`s; `scrollbar.rs` is the scrollbar over output that lives in the engine. |
| `ui/` | Building blocks that know nothing about projects: `palette.rs` (the Ctrl+P-style popup), `popup.rs` (its frame), `status_bar.rs`, `status_details.rs` (a whole status message, scrollable), `tabs.rs`, `sliding.rs` (lists reordered by dragging an item along them: the tabs, the project rows), `buttons.rs`, `prompts.rs` (the platform's dialogs: questions, picking files and folders), `menus.rs` (context menu entries several menus share), `panel_header.rs` (the row at the top of a panel), `tree_row.rs` (the rows of the trees: height, indent, arrow), `toasts.rs` (errors in the window's corner), `icons.rs`. |

#### The window (`shell/`)

| File | Responsibility |
| --- | --- |
| `mod.rs` | `Shell`: it owns the desktop's `Ide`, attached to the core, keeps one `WorkspaceView` per loaded workspace (this engine's or a remote one) and hands each the engine's events. |
| `projects.rs`, `machines.rs` | Opening, showing and closing projects; adding and removing machines, opening projects on them, showing their Leads. |
| `flows.rs` | What the window asks in a palette whatever project shows: the steps of a remote plugin's flow, and a question asked meanwhile. An open flow keeps the keyboard. |
| `close_guard.rs` | Asking to save before the window or a project closes. |
| `project_keys.rs`, `window_tools.rs`, `column.rs` | The keys that switch projects; the desktop as the core asks things of it (`DesktopWindow`): its MCP tools and showing projects; resizing the panels by dragging their edge. |
| `projects_panel/` | The Projects panel, a tree rooted at the Lead's machine: its projects, then each machine it added, which shows its projects and machines once expanded (`mod.rs` the panel, `tree.rs` the levels and a machine's row, `load.rs` the bars of how busy a machine is, on its row and in the panel's header, `rows.rs` a project's row, `numbers.rs` picking one by its number, `open.rs` the button that opens a project). |
| `forms/` | The dialog that asks for a form's values (`dialog.rs`), for a project made from one (`project_forms.rs`) and for where a person's new thread works (`thread_forms.rs`). |
| `chats/chat_panel.rs`, `chats/lead_panel.rs` | The Chat panel, right of the Projects panel, with the chat of the project shown; the Lead panel, left of it, with the Lead's chat of the machine chosen last. |
| `chats/agent_chat.rs`, `chats/kept.rs` | A chat both panels show, agent-chat's view of one folder on one machine, and what the engine remembers of it. |
| `chats/agent_watch.rs`, `chats/project_threads.rs` | The threads of every project listed and of their machines' Leads, as the hosts of the machines report them: the title bar's switch, Ctrl+Tab and, a project's, the dots of the Projects panel. |
| `chats/selection.rs` | Showing the workspace of the thread a project's chat shows, resolved off the window's turn, the answer dropped when another selection came since, with a notice while it opens or when it cannot. |
| `chats/actions.rs`, `chats/branches.rs`, `chats/project_picker.rs` | What a chat asks the window to do for a thread, carried out in the workspace that thread works in; switching the branch a thread works on; choosing the project of a draft. |
| `tests.rs`, `tests/` | The window clicked through on GPUI's test platform, with a host inside the test. |

#### A workspace's view (`workspace/`)

| File | Responsibility |
| --- | --- |
| `mod.rs`, `actions.rs`, `overlays.rs` | The view and its reconciliation with the engine; the commands and key bindings; what floats over it. |
| `layout.rs`, `title_bar.rs`, `main_menu.rs`, `run_toolbar.rs`, `status_bar.rs` | How the window is laid out for the workspace, and the bars around it. |
| `editor_area.rs`, `agent_tabs.rs`, `thread_notice.rs` | The document tabs and the document shown; the chats' subagents as tabs after them; what shows in their place while a thread has no workspace yet. |
| `documents/` | What a document's tab shows: its editor, kept in step with the engine (`editors.rs`), the reference counts above its symbols (`code_lens.rs`: spacer rows the editor makes room with, and the counts drawn over them), a picture (`image_tab.rs`), the details of a test (`test_tab.rs`), Markdown (`markdown_preview.rs`), a web page (`web_page.rs`). |
| `side_panel.rs`, `explorer/` | The right panel; the Solution Explorer and editing files in it (`edit.rs`). |
| `terminal_panel.rs`, `terminal_tabs.rs` | The bottom panel and its tabs. |
| `plugin_tree.rs`, `plugin_views.rs`, `query_bar.rs`, `query_results.rs` | What a project's plugin shows: its tree in place of the explorer, its views (`crates/view-ui` draws them), and a query's context and results. |
| `implementations.rs`, `thread_palette.rs` | Go to Implementation; the palette that switches between the threads of every project. |

### The phone app (`mobile/rust/src`)

It has no engine: `crates/remote-client` reaches each machine's. [mobile.md](mobile.md) says
what each screen does.

| Module | Responsibility |
| --- | --- |
| `app.rs`, `secrets.rs`, `fonts.rs`, `assets.rs` | Starting the app on the platform: its folder, the device's key, fonts and icons. |
| `profiles.rs`, `chats.rs`, `kept.rs` | What the phone keeps, as JSON in the app's folder: the machines and where the user was (`Place`); each chat's active threads and the one it shows, by `ChatKey`. |
| `machine.rs`, `fleet.rs` | One machine's connection, kept up; all of them. |
| `tools.rs`, `page_server.rs` | The machine's MCP tools the pages use, typed; the web pages opened in the phone's browser, served from the device. |
| `phone.rs`, `phone/navigation.rs` | `Phone`, what fills the screen, and Back; the stack of screens and what one asks to show next (`Ask`). |
| `phone/agents.rs`, `phone/requests.rs`, `phone/notifications.rs`, `phone/inbox.rs`, `phone/ntfy.rs`, `phone/link.rs`, `phone/drawer/` | How the threads stand on every machine online (`AgentWatch`) and what they ask (`Requests`), and what shows it: the banner of a new request over any screen, the inbox behind the bell with all of them and the ntfy app to hear of them while code-code is closed, a notification's link opening its thread, and the drawer of threads (`gesture.rs` its slide, `git.rs` the branches and changed files, `list.rs` its rows). |
| `phone/home.rs`, `add.rs`, `machine.rs`, `browse.rs`, `create.rs` | The screens before a project: the machines and their projects, adding one, one not online yet, its folders, a project made from a form. |
| `phone/project.rs`, `phone/project/` | A project's screen: its chat (`chat.rs`), the bar of its pages (`toolbar.rs`), Explorer, Changes and Run, and which workspace they act in (`route.rs`). |
| `phone/project_picker.rs`, `thread_form.rs`, `form_fields.rs` | Changing the project of a draft; asking where a new thread works. |
| `phone/file.rs`, `terminal.rs`, `image.rs`, `subagent.rs` | A file or a diff, a shell, pictures and a subagent on the whole screen. |
| `phone/ui.rs`, `phone/ui/`, `phone/colors.rs` | What the screens share: rows, headers, buttons and colors. |
| `scripted.rs`, `scripted/` | A machine inside the app, for the tests and the preview. |

## How a frontend works with the engine

- **Reading:** a frontend holds each workspace as a `WorkspaceHandle` and reads it through the
  `WorkspaceState` trait (`handle.read()`), whether it runs here or on another machine, and
  draws what it finds. Nothing is copied into view state that the engine already holds.
- **Changing:** it sends `Command`s (`OpenFile`, `Build`, `SelectFrame`, `ToggleBreakpoint`...)
  through the handle; each answers with a `Reply` future, or an error. Here that is
  `Workspace::apply`; for a remote workspace the command goes to the other machine.
- **Hearing about changes:** the engine queues `Event`s. A frontend subscribes, and on
  `WorkspaceChanged` reads that workspace again. Events are never delivered while the engine is
  changing, so a frontend never sees half an update.
- **Things only a frontend can apply:** the engine keeps counters (revisions) for what it changed
  that a view holds itself: a document's text it replaced (`text_revision`), a caret it moved
  (`cursor_revision`), breakpoints and the current statement (`marks_revision`), a new explorer
  scan (`explorer_revision`), and what should have the keyboard (`focus_request`). The desktop
  app's `WorkspaceView::reconcile` applies whatever grew since it last looked; doing it twice
  changes nothing.
- **Edits flow the other way:** the desktop editor sends typed text (`set_document_text`), line
  edits for breakpoints to follow (`follow_edits`) and caret moves (`set_cursor`) to the engine.
- **Platform requests** (open a browser, clipboard) are events too; the window carries them
  out, the headless service logs the URL and ignores the clipboard. What a terminal copies goes
  only to the windows of its own machine (D-47).

## Threads and async work

- **Engine thread:** all engine state. Its tasks (`runtime::spawn`) run while the host drives the
  runtime: the desktop app polls it from the UI thread, so engine and UI share one thread; the
  service blocks its main thread on it.
- **Background pool (`runtime::background`):** solution scans, `git`, searches, TCP readiness
  checks before opening the browser.
- **Terminal I/O threads:** one per pseudo-terminal (from `alacritty_terminal`), feeding the
  terminal grid; the engine emits `TerminalChanged` on wake-ups.
- **File watcher thread (`notify`):** sends changes over a channel; the workspace debounces them
  (about 250 ms) and then reloads clean documents or rescans the tree.
- **Debugger threads:** two per app under the debugger, one writing requests to netcoredbg and
  one reading its answers and events; engine tasks await them.
- **Language server threads:** the same two per running language server (one per project
  whose plugin has one, once a document of its language is open). The reading thread also answers the server's own requests.
- **MCP threads:** one listener thread plus one thread per connection. Protocol messages
  (`initialize`, `tools/list`) are answered there; `tools/call` is sent to the engine thread
  over a channel, runs there as a task, and the connection thread blocks until the reply arrives.

## The F5 flow

```mermaid
sequenceDiagram
    participant U as User or agent
    participant W as Workspace
    participant B as Build terminal
    participant R as Run terminals
    U->>W: Start (F5, toolbar, MCP start)
    W->>W: save all, close previous Build/Run tabs
    W->>B: dotnet build (startup.slnf when several projects)
    B-->>W: exited with code
    alt code 0
        W->>R: dotnet run --no-build per startup project
        W->>W: poll the app URL, open the browser when it answers
    else build failed
        W->>W: count errors and warnings, status bar shows failure
    end
```

Run state per workspace: `Idle` → `Building` → `Running` → `Idle`. Stop kills every non-shell
terminal's process tree and returns to `Idle`, keeping the tabs so their output stays readable.

## Debugging

F5 builds as above, then starts each app under its own debug adapter instead of its run command.
Each `App` of the plugin's `StartPlan` carries a `DebugSetup` whose `prepare` (run in the
background) returns the `DebugLaunch`: the adapter program, its arguments and the `launch`
request. For .NET, each app runs under its own netcoredbg:

1. In the background: netcoredbg is found (or downloaded, the first time), and
   `dotnet msbuild -getProperty:TargetPath` says where the built program is;
   the launch profile gives the environment (`environmentVariables`, `applicationUrl` as
   `ASPNETCORE_URLS`), the arguments and the working folder, as `dotnet run` would apply them.
2. `initialize` and `launch`; on the `initialized` event, every file's breakpoints,
   `setExceptionBreakpoints` (`user-unhandled`) and `configurationDone`.
3. The app's output arrives as `output` events and is fed to an output-only `Terminal` (no
   pseudo-terminal, so no input). Its `exited` and `terminated` events end the tab like a
   process exit, so the run state follows the same path as without the debugger.
4. On `stopped`, `stackTrace` fills the workspace's `DebugView`; it asks for scopes and
   variables, and opens and marks the frame to show. The Debug tab of a frontend draws it.
   With several apps, the one in focus shows: the last that paused, then, once it goes on or
   ends, another that is still paused. A step keeps the focus, as its app pauses again.

Breakpoints and the current statement live in the workspace's `DebugMarks`; each editor of the
desktop app draws its file's share through a line decoration provider. Frame and variable ids
are valid only while the app stays paused, so answers for an earlier stop are dropped. Stop kills each netcoredbg process tree, which takes the app with it.

### Server adapters and child sessions

An adapter can also be a server (`DebugAdapter::Server`), as js-debug is for Node.js: the
plugin picks a free port, the engine starts the server and connects the app's first session.
The adapter debugs every Node.js process the script starts (with `npm run`: npm, then the
app) in a session of its own and asks for each with a `startDebugging` request; the workspace
answers it, connects another session to the same port and sends it `initialize` and the
`launch` the request carries. Each session is a `DebugTarget` with its own `DapClient`, so a
stop, the call stack and stepping act on the process that stopped; they share the app's
output tab and point to the app's first session (`root`), which holds the `AdapterServer`.
When that session ends, its children end with it and dropping the server kills its process
tree, the debugged processes included. The F5 build step is optional (`StartPlan::build`):
for Node.js it is the dependency install when `node_modules` is missing, and otherwise the
script starts at once.

## Projects and lifetimes

- `Ide.projects` holds every listed project; its workspace is `None` until the project is first
  selected (or targeted by an MCP call), then the `Workspace` lives until the project is closed.
- While no project is open, the `Ide` keeps a start-page workspace (no project, one shell).
- The desktop app keeps a `WorkspaceView` per loaded workspace and renders only the active one.
  Background workspaces keep their terminals, processes and file watchers alive.
- The `ProjectsPanel` entity is shared: every workspace view places the same panel in its
  layout, so the list and its width are identical whichever project is shown.
- Workspace views ask the shell to open or close projects by emitting a `WorkspaceEvent`; the
  shell asks the user what only a window can (save first?) and then calls the `Ide`.

## Title bar and input on Windows

The whole title bar is a window drag area. On Windows, a press on any element inside it is
reported to the OS as the caption unless the element *occludes* the drag area. Every clickable
title-bar element (document tabs, ☰ menu, run toolbar) therefore calls `.occlude()`. Without it
the click turns into a window move and never reaches the element.

## Persisted state

`%APPDATA%\code-code\state.json`:

| Field | Meaning |
| --- | --- |
| `recent` | Recently opened solutions (seeds the first project on first run). |
| `projects` | Solutions listed in the Projects panel, in order. |
| `active_project` | The project shown on start. |
| `projects_width` | Width of the Projects panel. |
| `projects_hidden` | Whether the Projects panel is hidden. |
| `bottom_panel_height` | Height of the bottom panel (a project's terminals). |
| `right_panel_width`, `right_panel_tab`, `right_panel_hidden` | Width of the right panel (Explorer, Search, Changes, Tests), the tab it shows (the Explorer when absent), and whether it is hidden. |
| `changes_layout` | How the Changes panel lays out the changed files: `tree` or `list`. |
| `machines` | The other machines added, each as its remote plugin saved it (for `code-code`: `host`, and `program` when given). |
| `lead_width`, `lead_hidden`, `lead_machine` | Width of the Lead panel, whether it is hidden, and the machine added whose Lead it shows (this machine's when absent). |
| `chats` | Per machine, folder and owner (the machine's Lead, or one project of the folder): the thread its chat showed last and its active threads (`kept_chats.rs`). The older lists kept by folder alone (`chat_threads`, `active_chat_threads`) are only where a chat of that folder starts the first time; each thread found there is checked before it is used. |
| `followed_threads` | The threads agents sent work to and are to be told of: the thread that sent it (`by`), the `machine` and `thread` it went to, whether that was `started` for it, the last turn it had before (`after_turn`) and the requests already `told`. |
| `thread_selections` | Per project: the thread it showed last with the workspace that thread works in (none for its own files). |
| `mcp_port` | MCP server port (default 47811); while another program has it, the core takes a free one and does not save it. |
| `solutions[<path>]` | Per project: `open_files`, `active_file`, breakpoints and watches, `bottom_panel_hidden`, plus the plugin's own settings beside them (for .NET: `configuration`, `startup` (profile name or `project:<path>`), `run_profiles` (launch profile per project); for Node.js: `script`; for Go: `startup` (the main package's folder in the module, `.` for the module's own) and `configuration` (`Debug` or `Release`); for Rust: `startup` (`package/binary`, or `example:package/example`) and `configuration` (`Debug` or `Release`)). |

These are the core's. Each UI keeps the same fields in a file of its own beside it, `desktop.json`
or `tui.json`, for its layout, tabs and chats shown; the first time it starts from the core's. The
port is always read from `state.json`.

The app writes a unique temporary file next to the state file and moves it into place once complete, so
it holds the last state or the new one, never half of one. A save that fails is an
`Event::Error`. When the state file cannot be read, the app moves it to
`state.json.unreadable`, adding a number if a previous backup exists. If the move fails,
the app keeps settings in memory for that session to preserve the original file.
`Ide::restore` reports the result along with any machine or remote project its plugin could not bring back.

Generated per solution: `<solution dir>/.vs/code-code/startup.slnf` (the solution filter used to
build several startup projects at once).

## Projects and their kinds

Plugins are compiled in and registered at start (`main.rs`). Each one owns one kind of project
(`ProjectPlugin::kind`, e.g. `dotnet`) and everything about it: the "Open" entry of the "+"
menu, the icon, the tools it installs, the explorer, the run toolbar's menu, build, run and debug
commands, build error parsing, the language server and its own MCP tools. One plugin handles a
project; there is no stacking. A path no plugin claims opens as a folder (`FolderProject`, kind
`folder`): its explorer lists its files except `.git` and the folders git ignores
(`git ls-files --others --ignored --directory`), which the watcher ignores too, and it has no
build or run. Files, git, search and terminals work for every kind.

The kind is saved with each project of the Projects panel; the workspace keeps a `Project`
(kind plus `ProjectModel`) and asks the model whenever it needs something kind-specific. The
.NET plugin claims `.sln`, `.slnx` and project files; the Node.js plugin claims folders with a
`package.json`; the Go plugin folders with a `go.mod` or `go.work`; the Rust plugin folders
with a `Cargo.toml`. A project saved as a folder opens with the plugin that claims it at the
next start. The watcher tells the model when files change (`refresh`), so the Node.js model
reads `package.json` again and its scripts stay current, the Go model looks for the module's
main packages again (reading only the `.go` files that changed), and the Rust model runs
`cargo metadata` again when a manifest, or a place Cargo finds programs in, changed. The .NET
model reads its solution once, when it opens.

### Adding a plugin

A new crate under `crates/plugins/`, depending on `code-code-core`, with a type implementing
`ProjectPlugin` and a type implementing `ProjectModel`; register it in `plugins()` in
`src/main.rs`. Its icon and "Open" label appear in the desktop app, its MCP tools in
`tools/list` (with a `project` argument added), without changes to the frontends.

## Code intelligence

A plugin describes its language server with a `LanguageServerSpec` (how to find or install it,
its arguments, the notifications that open the project and say it has loaded); the workspace
runs it the same way for every kind. For .NET, each workspace runs Microsoft's Roslyn language server (`roslyn-language-server`, the
.NET tool behind the C# extension for VS Code) once a C# document is open:

1. In the background: the server is found on the `PATH` or in code-code's local app data, or
   installed there with `dotnet tool install --tool-path` (the shell already did that at start
   while a .NET project is listed).
2. `initialize` (the solution's folder as the workspace folder), `initialized`, then
   `solution/open` (or `project/open` for a project file). Once that is sent, every open C#
   document goes over with `didOpen`; edits send the whole text (`didChange`), closing sends
   `didClose`, and a rename closes the old path and opens the new one.
3. The server reports `workspace/projectInitializationComplete` when the solution has loaded.
4. Each C# editor of the desktop app has a `DefinitionProvider` that asks the workspace's
   `definition_request` (`textDocument/definition`: F12, Ctrl+click, the context menu). The
   editor hands the target back to the workspace (`open_position`), which opens the file (a
   temporary one for decompiled framework source) and puts the caret there. Agents use the
   same request through `go_to_definition`. Columns are UTF-16 on the wire and converted both ways.
5. Agents also read a file's outline (`textDocument/documentSymbol`), hover
   (`textDocument/hover`) and the project's symbols by name (`workspace/symbol`) through
   `get_file_outline`, `get_hover` and `search_symbols`, which start the server the same way.
6. Each editor that goes to definitions also shows how many places use each type and member above its line
   (D-23). It asks `Command::ReferenceCounts`: the workspace asks the server for the
   document's symbols (`textDocument/documentSymbol`), keeps the types and members, and sends
   a `textDocument/references` for each (declaration aside) before awaiting the first answer,
   so the server works on them together. It answers nothing until the project has loaded.
   `WorkspaceState::references_revision` grows when the server has loaded the project and with
   every change of a document it reads; the editor of the active document asks again once it
   has stayed the same for half a second. Clicking a count (or Shift+F12) sends
   `Command::References`, answered with each place and the text of its line, which agents get
   from `find_references`.
7. Ctrl+F12 in an editor that goes to definitions sends `Command::Implementations`
   (`textDocument/implementation`), answered with each implementation and the text of its
   line: one opens at once, several are listed in a palette, as Visual Studio does. Agents get
   the same from `go_to_implementation`.
8. Agents change code through the server too. `rename_symbol` asks `textDocument/rename`
   and `apply_code_action` the code action of its title (`textDocument/codeAction`, told the
   file's diagnostics, then `codeAction/resolve` when the server fills its changes in only
   then); `Workspace::apply_workspace_edit` works out every file's new text from the
   `WorkspaceEdit` before writing the first one through the editor (`write_file`). The IDE
   declares no resource operations, so servers send text edits only. `get_symbol` and
   `edit_symbol` find a declaration by its name in the file's outline
   (`textDocument/documentSymbol`, `workspace::find_symbol`) and read or replace its whole
   lines. Before each of these, the server is handed the file's text as the editor has it
   (`hand_current_text`), after the disk changes the watcher saw, so its places are of that text.
9. While the server starts, loads the project or reports work of its own (`$/progress`, which
   `language_server/progress.rs` keeps: rust-analyzer's `Indexing 45% · 12/30 (serde)`), the
   workspace says so in `WorkspaceState::server_work`: the status bar of the project's window
   shows it, and `get_status` answers it as `language_server`. When all the work has ended,
   `references_revision` grows.
10. The workspace keeps the problems the server finds in the code (D-24), per file, in
   `language_server/diagnostics.rs`: those it reports by itself
   (`textDocument/publishDiagnostics`: gopls, and rust-analyzer for `cargo check`'s) and those
   it answers when asked (`textDocument/diagnostic`: Roslyn, TypeScript's server, and
   rust-analyzer for its own checks), which the workspace asks for half a second after the
   last change. To keep the server's view the disk's, `workspace/code_intelligence.rs` and
   `code_intelligence/live_diagnostics.rs` tell it what the watcher saw (`workspace/didChangeWatchedFiles`),
   hand it the files it reads that changed there (`didOpen`, then `didChange` as they change
   again: it follows them like open documents, at most 100, the ones handed longest ago closed
   first) and tell it of saves (`didSave`, which starts rust-analyzer's `cargo check`). Agents
   read the problems with `get_diagnostics`, which waits for `Workspace::live_diagnostics_settled`;
   the activity log reports `diagnostics_changed` when the counts of errors and warnings change.

The server ends with its project, and when the app quits.

## Remote projects

```mermaid
sequenceDiagram
    participant W as Window (here)
    participant R as code-code-remote (here)
    participant S as ssh
    participant X as code-code there
    W->>R: Add Remote code-code Machine... (palette flow)
    R->>S: ssh host -- echo %COMSPEC% $PSHOME (which shell?)
    R->>S: ssh host -- read remote.json (in that shell's words)
    R->>S: ssh -W 127.0.0.1:port host, token, Hello
    S->>X: the running code-code (when none runs: ssh host -- code-code --remote-stdio starts one)
    R->>X: ListProjects, then WatchProjects (the list, and each change of it)
    R->>X: ListDirectory / CreateFolder / OpenProject / CloseProject
    R->>X: TestForm / CreateProject / EditForm / EditProject (a SQL server there)
    R->>X: Attach project, or Attach Lead
    X-->>R: the workspace, then batched updates
    W->>R: Command (typed text as deltas)
    R->>X: Command
    X-->>R: Reply, updates
```

- **Flow:** the plugin's `Flow` answers each palette step with the next `Pick` (machine, or
  folder) until it ends with what it `Found`: `Found::Machine`, a `RemoteMachine` (Add
  Machine), or `Found::Projects`, the `RemoteProject` opened (Open Project on a machine), which
  the shell adds to the `Ide`.
- **Forms:** a server's `Welcome` lists its plugins' creation forms (`RemoteMachine::creation_forms`).
  The `Ide`'s form methods (`ide/forms.rs`: `test_form`, `create_project`, `edit_form`,
  `edit_project`) take the machine, or the project, and run on this machine or ask the other
  one, so the dialog is the same for both. Changing a project there opens it again there: the
  server sends `Closed` for its workspace before the answer, and the `Ide` attaches it again.
- **Machines:** a `RemoteMachine` added to the `Ide` sends its list of projects each time it
  changes (the server pushes it to a connection that watches it), and the `Ide` keeps its list
  in step. The Lead panel shows the Lead of `lead_machine` (`Ide::show_lead`), connecting to
  it; the Projects panel connects to a machine when it is expanded (`ProjectsView::expanded`).
- **Machines of machines (D-19):** a server says which machines it added (`WatchMachines`);
  the engine lists them as `workpc/buildbox` while workpc is connected. Reaching one, a
  `Host` opens a tunnel through the host of the machine that added it (`OpenTunnel`): that
  machine's server (`server/tunnel.rs`) connects with its own `spawn_connection` and passes
  the messages, as `Tunnel` / `Tunnelled`, inside its connection. Once a tunnel reaches the
  machine, the machine that opened it connects to it for itself too (`Reach::connect_added`),
  so that its own lists show the machine online. `transport.rs` holds both
  ways: `spawn_connection`, and the `Host`'s `Transport`, which is `Ssh` or `Tunnel`; nothing
  above it tells them apart. `Hosts` (`hosts.rs`) keeps one `Host` per machine.
- With protocol 2, each desktop keeps a separate set of tabs. A `Replica` applies
  switches, moves and closes immediately, using document IDs so earlier requests
  can still be in flight. It keeps the last order received from the host to apply
  incoming text deltas, then reapplies any pending actions. A conflicting edit
  can cancel a close. The client remembers the file paths and active file for
  reconnects and sends `RestoreFiles` on attachment.
- **Lost connections (D-36):** ssh ends a connection whose machine stays silent. `keep_attached`
  (`host/attachments.rs`) then attaches each `Replica` again, waiting longer after each attempt
  that fails. The replica goes on showing what it had, and takes what is typed, until the new
  attachment opened its files, diffs and queries again (`Replica::show_arrived`); then its
  unsaved texts are sent, except those of documents that changed there meanwhile. The documents
  come back under other ids: the window gives each file the editor it had (`Editors::sync`).
- The host mirrors each attached desktop's tab metadata, cursor, selection, focus
  and history under its `FrontendId`. Each file has one buffer, disk version and
  language server subscription. A disconnect releases unneeded clean buffers.
  Unsaved buffers remain available for reopening and project close review.
- MCP file operations use the calling connection's editor. An unbound jump goes
  to the last active connected editor or viewer, falling back to the host editor.
  The debugger records the starting client separately. A phone uses
  `WatchNavigation` for the visible project or thread and `read_file` for text and
  byte transfers. It needs no desktop editor subscription.
- **Versions:** `Hello` and `Welcome` carry `PROTOCOL`, the version of the messages. Two sides
  that speak different ones connect all the same: the machine's row, in the Projects panel
  and on the phone, shows a warning (`mismatch`), and what one says that the other doesn't
  know fails. Raise it with any change to the messages or to what they carry.
- **Names:** `Hello` and `Welcome` carry the `computer` each side runs on, too (`me@workpc`; a
  phone's maker and model). A tunnel passes the client's own `Hello` on, so the machine at its
  end knows the client, and adds the computer it comes `through`. A client also says its
  `identity`, which tells it from others of the same name: a text of its own kept in the config
  folder (`identity.rs`), or the fingerprint of the phone's ssh key. The core keeps who is connected
  for as long as they are (`Ide::callers`), and says it to those who watch it (`WatchCallers`).
  An older code-code says none of this, and passes over what it is told.
- **Parents:** a machine's parents are the callers connected straight to it, other than its own
  UIs. `ChangeCallers` removes, blocks or unblocks one: the core ends its sessions with
  `Dismissed`, which has a removed one take the machine out of its list and a blocked one stay
  disconnected. Those blocked are in the core's state, and refused when they say `Hello` (D-51).
- **Tests:** `OfferTests` gives a test machine the list of a checkout's files and is answered with the
  hashes it lacks, which `SendTestFiles` sends in pieces. `RunTests` has it run a command on them,
  told of with `TestsHeard`; `EndTests` or the end of the connection stops it (D-52).
- **Text:** an editor's change is sent as a delta against the document's version. When
  another frontend changed it first, the whole text is resent.
- **Passwords:** ssh runs without `BatchMode`, with `SSH_ASKPASS` set to code-code itself. That
  helper (`askpass.rs`) sends ssh's prompt to the code-code that started ssh over a local port
  with a token; the engine emits `Event::Ask` with a `Question`, the window asks it in the
  palette's place (hidden typing for a secret; a flow waiting there goes on after it) and the
  answer goes back to ssh. The core passes the question to the window used last, and declines
  while none is attached.
- **Connecting** (`connect.rs`): a code-code running there is found through its `remote.json`,
  read with the command of the shell the probe found, and reached with `ssh -W` to its port.
  When none runs, ssh runs `code-code --remote-stdio` (quoted for that shell), which starts
  one. When that shell says there is no such program, the flow asks where code-code is there;
  `Hosts` keeps it per machine and the machine's projects save it. A password typed for the
  first ssh is reused by the next ones once ssh got in with it.
- **Serving:** `RemotePlugin::serve` runs in the core. It listens on
  `127.0.0.1` and writes the port and a token to `remote.json` (private to the user), where
  other machines find them through ssh. It is withdrawn when the core stops.
- **One core (`core_seat.rs`):** the core holds a lock on `core.lock`, beside the `state.json` it
  saves, for as long as it runs; the system takes it back however the core ends. Only its holder
  writes `core.json` (private to the user): the port and token for this machine's UIs, commands
  and relay, and the port MCP is served on. `CoreAddress::read` gives it only while the lock is
  held, so what a killed core left there counts for nothing.
- **This machine's UIs (D-38):** a UI's `Ide` (`ide/attached.rs`) holds the core as one more
  machine, named `HERE` (the empty name, which a project's `machine()` gives as none), and its
  projects as replicas. `running.rs` finds the core by its `core.json` or starts it, saying what it says in
  `serve.log`; `Transport::Local` reaches it. `AttachWindow` makes the connection a window of the
  core's: the core sends it `WindowCall`s (a tool, a project or file to show, a question) through
  `server/window.rs`, answered in `host/window.rs`. `ProjectShown` says which window was used
  last; `MoveProject` and `ChangeMachines` change the core's lists. A UI started with another
  protocol than the core refuses, saying how to end that one. When the connection is lost the UI waits for a
  core to come back, then starts one. A core started so (`serve --for-ui`, `Welcome::ends_with_uis`)
  ends once no window is attached, or none came within 30 seconds: the system closes a killed
  UI's connection, which detaches its window. A quitting UI waits for the core's answer to what was
  typed last (`Core::settle`).
- **MCP:** a tool naming a remote project is forwarded to the other machine's tools, with
  `project` as that machine names it.
- **Threads' workspaces:** protocol 2 (`VALIDATED_THREADS`) checks every action on a thread's
  workspace against where the thread works. `AttachThread` and `ThreadTool` carry the revision of
  where the thread works that the client last heard (`expected_revision`); the machine reads the
  thread from its chat's host and refuses, changing nothing, when the thread works elsewhere
  since, so a client looks again. Threads working in the same checkout there share one copy
  here (`WorkspaceKey::Remote`), which follows the newest thread still working in it.
  `ThreadChoices` and `ConfigureThread` ask the machine what a new thread of a project can work
  in and set the chosen place up there, with the same core types as here (`ThreadChoices`,
  `PreparedThread`). Closing a remote project asks the machine for what it would lose first
  (`ReviewClose`), then closes it as the person answered about that review (`CloseReviewed`);
  a plain `CloseProject` never discards. A machine with an older protocol still serves what it
  knows; an action that needs these checks tells the user to update code-code there instead of
  sending it.
