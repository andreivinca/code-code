# Architecture

## Overview

code-code is a headless engine with frontends. The engine (`code-code-core`) holds every
project, document, terminal, build, run and debug session, and knows nothing about how they are
shown. Two frontends drive it today, both through the same methods:

- the **desktop app** (`code-code-gui`): a window that shows the engine and passes what the
  user does on to it;
- the **MCP server** (`code-code-mcp`): tools coding agents call over HTTP or stdio.

`code-code` opens the window with both running. `code-code serve` runs the engine and the MCP
server with no window at all, as a service piloted by agents. A terminal UI would be a third
frontend of the same engine.

A project can also run in another machine's code-code (D-16), added as a machine (D-18). A
remote plugin gives the local engine a replica of that workspace. Both machines edit the same
buffers and keep their own file tabs. Each machine also has its Lead: a
chat, in no project, with the coding agents leading the work there, in its home folder; they
run in agent-chat's host on that machine, reached through the remote connection (D-20, D-21).

```mermaid
graph TD
    Main[code-code: main.rs] -->|window| Gui[code-code-gui]
    Main -->|serve| Mcp
    Gui --> Core
    Gui --> Mcp[code-code-mcp]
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
| `crates/remote-protocol` | Messages, framing and paged file reads shared by the desktop and phone. |
| `crates/document-ui` | Source editor defaults, preview state, Markdown links and inline images, SVG rendering and image display. Desktop and phone supply workspace access, navigation and controls. |
| `crates/remote-client` | Connects to another machine's engine over SSH or a byte stream. |
| `crates/form-ui` | GPUI controls and editing state for plugin forms. The engine owns field definitions and conditional validation. Desktop and phone choose the layout. |
| `crates/touch-kit` and `crates/terminal-ui` | Shared touch controls, image format detection for files and chat, and terminal views. |
| `mobile/rust` | The phone client and its desktop preview. It uses the remote client and embeds the same chat as the desktop. |
| `crates/agent-chat/protocol` (`loft-protocol`) | What the chat's host and its clients say to each other: Agentloft's protocol, copied so a long thread's outline carries the subagents and artifacts of the turns it leaves out. Agentloft's crates take it in place of theirs. |
| `crates/agent-chat/core` (`agent-chat-core`) | The chat's host, taken from Agentloft: the threads and their agents (Claude Code, Codex, ACP agents), in a store of its own. No UI. |
| `crates/agent-chat/host` (`agent-chat-host`) | The program that runs `agent-chat-core` on a machine, serving its clients on a local socket, or one over stdin and stdout (`bridge`), which code-code starts. |
| `crates/agent-chat/connect` (`agent-chat-connect`) | How the chat's client reaches a host: its socket, or a `Link` code-code gives it. |
| `crates/agent-chat/chat-ui` (`agent-chat-ui`) | The chat's view on GPUI Kit (`ChatView`) and its store, the host's client. |
| `crates/checkout` (`code-code-checkout`) | A shared OS lock per Git checkout for agent turns and an exclusive one for branch changes. Both the engine and the chat host use it independently. |
| `crates/core` (`code-code-core`) | The engine. No UI dependency: it compiles and runs without a display. |
| `crates/mcp` (`code-code-mcp`) | The MCP server and its tools, over the engine. |
| `crates/gui` (`code-code-gui`) | The desktop app on GPUI Kit: views of the engine's state. |
| `crates/chat` (`code-code-chat`) | The projects' chats with coding agents, on the chat's crates (`crates/agent-chat`, taken from Agentloft): `runtime.rs` (the tokio runtime agent-chat's client needs, apart from the engine's), `link.rs` (`Opener`, which reaches a machine's `agent-chat-host` through the engine, and the stream a client talks over), `threads.rs` (what the MCP tools do with a project's threads: list, send, read, wait, stop). |
| `crates/plugins/dotnet` (`code-code-dotnet`) | The .NET plugin: solutions, `dotnet build` / `dotnet run`, netcoredbg, Roslyn. |
| `crates/plugins/nodejs` (`code-code-nodejs`) | The Node.js plugin: `package.json` scripts, npm/pnpm/yarn/bun, js-debug, TypeScript's language server. |
| `crates/plugins/go` (`code-code-go`) | The Go plugin: modules and their `main` packages, `go build`, Delve, gopls. |
| `crates/plugins/rust` (`code-code-rust`) | The Rust plugin: Cargo packages and workspaces (`cargo metadata`), their binaries and examples, `cargo build`, CodeLLDB, rust-analyzer. |
| `crates/plugins/remote` (`code-code-remote`) | The remote plugin for another machine's code-code, over ssh: the Add Project flow, the replica of a remote workspace, serving this engine's projects to other machines, its MCP tools. |
| `crates/plugins/sql` (`code-code-sql-plugin`) | The SQL Server plugin: a PostgreSQL or SQL Server server as a project added from a form (`settings.rs`: its folder in code-code's configuration folder, the password apart), its connections per database (`session.rs`), the database tree (`tree.rs`) and its actions (`actions.rs`: Select Top, Edit Top, Design, Script as...), query results (`results.rs`), editing rows (`editing.rs`) and a table's design (`design.rs`), autocomplete (`completion.rs`), and its database drivers (`drivers/`): a `Connection` to a PostgreSQL (tokio-postgres) or SQL Server (tiberius-ng) database on a tokio runtime of its own (`runtime.rs`), its catalog (`schema.rs`), running scripts and their results (`results.rs`, `values.rs`), splitting a script into statements or batches (`script.rs`), quoting and literals per engine (`dialect.rs`), the statements that edit a table's rows (`edit.rs`). |
| `code-code` (`src/main.rs`) | The binary: opens the window, or serves headless (`serve`), plus `--dump <solution>` (parser diagnostic), `--mcp-stdio` (MCP bridge), `context` (the user's editor context as JSON, for agents' hooks) and the hidden `--remote-stdio` (the remote plugin's relay, run by ssh). |

### The engine (`crates/core/src`)

| Module | Responsibility |
| --- | --- |
| `runtime.rs` | Where the engine runs: a single-threaded executor (`spawn`), a thread pool for blocking work (`background`), and `Model` / `WeakModel`, the shared state tasks update between their awaits. The desktop app drives it from its UI loop, the service with `block_on`. |
| `events.rs` | `Event`s the engine queues for its frontends (`ProjectsChanged`, `WorkspaceChanged`, `TerminalChanged`, `DiskChanged`, `OpenUrl`, clipboard requests, `Ask` with a `Question` only the user can answer, `Error` for a failure the user should know of), and the ids of workspaces, documents, terminals and frontends (`FrontendId`). |
| `paths.rs`, `process.rs` | Path comparison and display, the folder of a project path, code-code's configuration folder, a program's name on this system and finding it on the `PATH`; starting a program without a console window, and `ProcessTree`, which kills a process with everything it started. |
| `install.rs` | What plugins install their tools with: a tool's folder per version in local app data, finding a tool or installing it once (`find_or_install`), filling a folder beside its place and renaming it when complete (`install_into`), downloading and unpacking a release, running an installer quietly. |
| `update.rs` | Whether a newer code-code has been released: the repository's latest GitHub release (asked for with `curl`, like the tools' downloads), compared with this build's version. |
| `framing.rs` | Messages framed by a `Content-Length` header, as the debugger and the language server send them, and `Connection`, which the clients of both share: the two threads that move the messages, and the requests waiting for their answer. |
| `git.rs` | Everything that runs `git`: branch, status, diff, worktrees, switching. |
| `agent_instructions.rs` | The user's suggestions for coding agents: `agent-instructions.md` in code-code's config folder, empty until the user writes it; an unchanged copy of the default earlier versions wrote is retired (D-35). |
| `document.rs` | Loads and saves files, preserving BOM and line endings; maps file extensions to highlighting languages. |
| `plugin/` | What a project plugin provides. `mod.rs`: `ProjectPlugin` (its kind, "Open" label, icon, which files it claims, the tools it needs, its MCP tools), `ProjectModel` (one open project: explorer scan, watched folders, saved settings, run menu, build and start plans, diagnostics, terminal environment, explorer row actions, language server, MCP status and tools) and `Plugins`, the registry. `mod.rs` also holds `ToolInstall`, the install of whichever of a plugin's tools are missing. `run.rs`: the plans and menus a model answers with (`RunMenu`, `BuildPlan`, `StartPlan`, `App`, `CommandLine`, `DebugSetup`, `DebugLaunch`, `Diagnostic`), and what plugins share of the run menu: the Debug/Release `Configuration` and reading and saving a choice in the project's settings. `diagnostics.rs`: the pieces compilers' messages share (`file:line:column`, the severity word). `folder.rs`: `ProjectFolder` (a folder opened as a project, and its scan with `Scan::of_folder`) and `FolderProject`, the built-in model of a plain folder. `discovery.rs` indexes plugin manifest names and extensions once per registry. The host matches these against the background Explorer listing and keeps matches by folder row in the workspace. `workspace/folder_changes.rs` reconciles small filesystem changes with the listing and catalog together. Remote desktop reads the matches from `RowInfo` and mobile from `list_files`. `view.rs`: what a plugin shows besides files, as data every frontend draws the same way (D-27): the `Form` that adds a project of it (a SQL server), the `TreeItem`s of the tree it shows in place of the explorer and their `ItemAction`s, the `View`s of the editor's tabs and of a query's results under it (a `Grid` of rows, edited and applied, or text), `Completion`s, and the `Effect`s it answers with. `remote.rs`: `RemotePlugin` (its Add Machine entry and `Flow`, restoring machines and projects, MCP tools, serving other machines), `RemoteMachine` (another machine: its projects as they change, its home folder for its Lead's chat, a chat with its agent-chat host, its Open Project flow, closing a project there, its plugins' creation forms and making a project of one there), `RemoteWorkspace` (a workspace running elsewhere, and changing its project when made from a form), `Found` and `RemotePlugins`. |
| `handle.rs` | `WorkspaceHandle`: a workspace as frontends hold it, this engine's or a remote one; `read()` gives its `WorkspaceState`, `send()` applies a `Command`. |
| `project.rs` | `Project`: what a workspace has open, its kind and its `ProjectModel`. |
| `debugger/` | A debug adapter over the Debug Adapter Protocol, started from the plugin's `DebugLaunch`: `adapter.rs` (starting it over stdio, or as a TCP server with `AdapterServer`), `client.rs` (`DapClient`: one session, its requests, events and the adapter's own requests), `types.rs`, `breakpoints.rs` (line breakpoints and how they follow edits), `inspect.rs` (variables and evaluation). |
| `language_server/` | A language server over the Language Server Protocol, described by the plugin's `LanguageServerSpec`: `client.rs` (`LspClient`), `server.rs` (`LanguageServer`), `symbols.rs` (a document's symbols, the project's symbols by name, hover), `positions.rs` (paths, URIs, UTF-16 columns), `progress.rs` (the work a server reports doing, such as indexing), `diagnostics.rs` (the problems it finds in the code, per file: those it reports and those it answers when asked). |
| `explorer.rs` | `Node`s of the explorer tree and their ids, and the scan of a folder project's files; plugins scan their own projects. |
| `search.rs`, `fuzzy.rs` | Find in Files over a project's files, and the fuzzy matching of Go to File. |
| `terminal/` | `Terminal`: a pseudo-terminal running a shell or command (or an output-only one for an app under the debugger), its grid, scrollback, exit and output text. `input.rs` sends a command or raw input to the process a terminal runs; `palette.rs` holds the terminal colors; `screen.rs` is `TerminalScreen`, what a terminal shows as lines of colored runs, which frontends draw; `selection.rs` selects its text, from a pointer or by lines of output, and reads what is selected. |
| `state.rs` | `AppState`, persisted as JSON, shared by the `Ide` and all workspaces. |
| `chat.rs` | `ChatLink`, the frames between a chat and agent-chat's host, and `open_here`, which starts `agent-chat-host bridge` on this machine (found beside code-code, else on the `PATH`). `Ide::open_chat` (`ide/chat.rs`) opens one on the machine a project is on: here (through `open_here`, unless `Ide::reach_chat_here` says how, as the window's tests reach a host inside them), or through `RemoteMachine::open_chat`, inside the connection to that machine. |
| `ide/` | `Ide` (`mod.rs`): the project list, the active project, lazy loading, opening (`Opened`: where the project is, and whether that added it), closing, the start page's workspace, the Lead's workspace (this machine's Lead, in no project), shutdown. `entries.rs`: `ProjectEntry` and `MachineEntry`, what the lists hold. `machines.rs`: the other machines added (whose projects the list follows, and the one the panels show), their remote projects, and following what each has open and added. `window.rs`: what is remembered of the window (which panels show, the right panel's tab, the Changes layout, the Projects panel's view). `project_paths.rs` finds a project by name, path or branch, or the one holding a path; `worktrees.rs` switches a project to another git worktree; `thread_workspaces.rs` opens the workspace a chat thread works in as its project's child, never listed (`ThreadBinding`, from the chat's host: the original's, a worktree of the thread's own, or a model its plugin made for it; a remote project's as a copy attached with `AttachThread`): `Ide::resolve_workspace` finds or opens it for an exact owner (`ChatProject`), thread and revision of where the thread works without showing it, `present` shows what was resolved and `presents` says whether it shows, `show_original` shows the project's own files; `thread_workspaces/registry.rs` keeps, per project, which workspace each thread works in by `WorkspaceKey` (the original, a mapped checkout two threads of the project share, a plugin's instance of one thread, or a remote destination), retargeting a remote copy to the newest thread still working there; `close.rs` reviews what a project would lose before it closes (`ProjectReview`: here, on its machine, or a copy of a remote one) and closes it as the person answered, refusing an answer about documents that changed since; `checkouts.rs` saves every editor of a checkout before its branch switches and reloads them after; `dependencies.rs` installs each plugin's missing tools while one of its projects is listed; `activity.rs` logs what happens in the projects (builds, apps, the debugger, saves, branches) by comparing each workspace before and after it changes, for agents that wait for it. |
| `workspace/` | `Workspace`: one project's state. `mod.rs` holds the struct, focus requests and persistence; each concern has its file: `documents.rs` (files and edits), `frontends.rs` (shared buffers and per-client editors), `navigation.rs` (back and forward), `run.rs` (build/run state machine), `debug.rs` (apps under the debugger: events, stepping), `debug_control.rs` (debugging as callers drive and read it: its state, a frame's values, pause, step and continue), `debug_view.rs` (the Debug tab's call stack, locals and watch rows), `debug_watches.rs`, `breakpoints.rs`, `code_intelligence.rs` (the project's language server, Go to Definition, references and their counts per symbol), `symbols.rs` (a file's outline, hover and the project's symbols, as agents read them), `live_diagnostics.rs` (the problems the language server finds in the code now, and keeping it told of what changes on the disk), `project_actions.rs` (explorer row actions and plugin MCP tools), `terminals.rs` and `bottom_panel.rs` (terminal tabs, the Debug tab and the plugin's view tabs), `plugin_views.rs` (the plugin's tree, its scratch texts that run in a context, its views and their grids' edits, applying the plugin's effects), `files.rs` (rename, create, copy, move, delete), `watch.rs` (the file watcher, explorer scans), `branch.rs`. `tab_list.rs` is the model behind both tab lists. `state.rs`: `WorkspaceState`, the read API frontends use, which a remote replica implements too; `command.rs`: `Command`, `Reply` and `Workspace::apply`, every change a frontend asks for. |

### The MCP server (`crates/mcp/src`)

| Module | Responsibility |
| --- | --- |
| `lib.rs` | `serve`: starts the server and runs each tool call as a task on the engine's thread. `agent_tools`: the same tools, for the remote plugins that serve them to other machines. |
| `server.rs`, `protocol.rs`, `bridge.rs` | Streamable HTTP on `127.0.0.1`, JSON-RPC messages, the stdio bridge and the `context` command. |
| `tools/` | The tools and the arguments of a call. `mod.rs`: `Tool`, the list of the server's tools (a tool's name is its variant's in snake_case), and what `tools/list` answers; `definitions.rs`: each tool's title, description and input schema; `schema.rs`: the arguments several tools share; `args.rs`: `ToolArgs`; `id.rs`: `ToolId`, which tool a call is for (the server's, a plugin's or the window's); `plugin.rs`: `PluginTool`, a tool a plugin adds. |
| `window.rs` | `WindowTools`: the tools the window that serves MCP adds for its own layout, listed as UI tools; `serve` has none. |
| `handlers/` | One handler per tool, grouped by what it acts on: `projects.rs`, `files.rs`, `editing.rs` (a file's text, through its editor tab), `explorer.rs` (the tree, row actions, search), `git.rs`, `activity.rs` (waiting for events, the user's editor context), `symbols.rs` (a file's outline, hover and the project's symbols, from the language server), `diagnostics.rs` (the problems the language server finds in the code now), `run.rs`, `debugging.rs`, `terminals.rs`, `instructions.rs` (the user's suggestions for agents). `target.rs` finds what a call acts on, by the tool's `Scope` (`tools/mod.rs`: the whole IDE, a listed project, its owner, the workspace a thread works in, or a remote replica) and who asks (`Asker`: a thread's agent, told by the chat's host which project and workspace its thread works in, or a client that is no thread's): the project it names, the one holding its `path`, the Lead (only the chat tools and `wait_for_events` take it), or, for a thread's agent that names none, the workspace its thread works in whatever the IDE shows. A path outside the workspace a call acts on is refused before anything changes. `chat.rs`: the chat tools, for a project's folder or the Lead's home folder. A call that names a `machine` is forwarded to that machine, and a call for a remote project (named, or holding the call's `path`) to where it runs. A call that waits (a build, a pause) polls the engine with `wait_until`. |
| `reports.rs` | The JSON the tools answer with, read from the engine's state. |

### The desktop app (`crates/gui/src`)

| Module | Responsibility |
| --- | --- |
| `lib.rs` | `run`: theme, key bindings, the window, and driving the engine's runtime from the UI loop; `init`, all of it but the window, is what the window's tests start from too. |
| `theme.rs` | The Visual Studio dark theme and the app's named colors. |
| `updates.rs` | Checking for a newer release at startup, every 6 hours and from ☰ > Check for Updates; what was found, which the status bar shows (a newer release links to its page). Nothing is downloaded. |
| `ui/` | Building blocks that know nothing about projects: `palette.rs` (the Ctrl+P-style popup, also the command palette and remote flows; without a list it is only its query box), `status_bar.rs`, `status_details.rs` (a whole status message, scrollable), `tabs.rs`, `sliding.rs` (lists reordered by dragging an item along them: the tabs, the project rows), `buttons.rs`, `popup.rs`, `prompts.rs` (the platform's dialogs: questions, picking files and folders), `menus.rs` (context menu entries several menus share), `panel_header.rs` (the row at the top of a panel), `tree_row.rs` (the rows of the trees: height, indent, arrow), `toasts.rs` (errors in the window's corner), `icons.rs`. |
| `terminal/` | `TerminalView`: draws a terminal's `TerminalScreen` and sends it keys (`keys.rs`), mouse reports (`mouse.rs`) and its size as `Command`s. `colors.rs` gives the terminal's colors as GPUI draws them, `blocks.rs` draws block elements as rectangles that fill their cells, `scrollbar.rs` is the scrollbar over output that lives in the engine. |
| `panels/` | Self-contained panels and palette contents: `search.rs` (Find in Files), `changes.rs` (git changes), `quick_open.rs` (Go to File), `references.rs` (Find All References: the places that use a symbol), `command_palette.rs` (Ctrl+Shift+P), `flow_palette.rs` (a remote plugin's Add Project steps), `question_palette.rs` (a plugin's question, such as ssh's password: the palette without a list, typed hidden for a secret), `debug.rs` (draws the workspace's Debug tab state and passes clicks back), `find_bar.rs` (a document's find and replace bar, above its editor). |
| `workspace/` | `WorkspaceView`: shows one engine workspace. `mod.rs` holds the view and its reconciliation with the engine; `editors.rs` keeps an editor per open document in step with it; `actions.rs` (commands and key bindings), `overlays.rs`, `remote.rs` (running a remote plugin's flow in the palette), `branch.rs`, `code_lens.rs` (the reference counts above an editor's symbols: spacer rows the editor makes room with, and the counts drawn over them), `explorer_view.rs` and `explorer_edit.rs` (the Solution Explorer and editing in it), and the window parts `title_bar.rs`, `editor_area.rs`, `side_panel.rs`, `terminal_panel.rs` with `terminal_tabs.rs` (the bottom panel's terminal tabs), `status_bar.rs`. |
| `shell/` | `Shell` (`mod.rs`): the window root. It owns the `Ide`, starts the MCP server and the remote plugins' serving, keeps one `WorkspaceView` per loaded workspace (this engine's or a remote one), hands each the engine's events, and asks the questions only a window can (save before closing?). Its other parts: `projects.rs` (opening, showing and closing projects), `machines.rs` (adding and removing machines, opening projects on them, showing their Leads), `close_guard.rs` (asking to save before the window or a project closes), `window_tools.rs` (the window's MCP tools, which change its layout). `projects_panel/`: the Projects panel, a tree rooted at the Lead's machine: its projects, then each machine it added, which shows its projects and machines once expanded, with Back in the header and a Lead button on each machine row (`mod.rs` the panel, `tree.rs` the levels and a machine's row, `rows.rs` a project's row and what the rows share, `guides.rs` the lines beside the rows, `open.rs` the button that opens a project); `lead_panel.rs`: the Lead panel, left of it, showing the Lead's chat of the machine chosen last (`Ide::show_lead`); `chat_panel.rs`: the Chat panel, right of it, with the chat of the project shown, while it shows (`Ide::show_chat`); `agent_chat.rs`: a chat both panels show, agent-chat's view of one folder on one machine; `chat.rs`: which project's chat shows, and opening the files a chat names in the project that holds them; `thread_selection.rs`: showing the workspace of the thread a project's chat shows, resolved off the window's turn, the answer dropped when another selection came since (a generation counter), with a notice per owner while it opens or when it cannot (Retry, Open Original), and `show_project`, the explicit return to a project's own files; `chat_actions.rs`: what a chat asks for a thread (a file, Changes, a subagent, a command), captured with its owner and thread when asked and carried out in the workspace that thread works in; `creation.rs` with `form_dialog.rs`: asking where a person's new thread works when its project's plugin offers a choice or settings; `chat_branches.rs`: switching the branch a thread works on; `column.rs`: resizing the panels by dragging their edge; `tests.rs`: the window clicked through on GPUI's test platform with a host inside the test. Every workspace view places them (`Panels`) and the ☰ menu above the first one shown. |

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
  out, the headless service logs the URL and ignores the clipboard.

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
| `right_panel_width`, `right_panel_tab`, `right_panel_hidden` | Width of the right panel (Explorer, Search, Changes), the tab it shows (the Explorer when absent), and whether it is hidden. |
| `changes_layout` | How the Changes panel lays out the changed files: `tree` or `list`. |
| `machines` | The other machines added, each as its remote plugin saved it (for `code-code`: `host`, and `program` when given). |
| `lead_width`, `lead_hidden`, `lead_machine` | Width of the Lead panel, whether it is hidden, and the machine added whose Lead it shows (this machine's when absent). |
| `chats` | Per machine, folder and owner (the machine's Lead, or one project of the folder): the thread its chat showed last and its active threads (`kept_chats.rs`). The older lists kept by folder alone (`chat_threads`, `active_chat_threads`) are only where a chat of that folder starts the first time; each thread found there is checked before it is used. |
| `thread_selections` | Per project: the thread it showed last with the workspace that thread works in (none for its own files), and whether the Projects panel folds its threads' rows. |
| `mcp_port` | MCP server port (default 47811). |
| `solutions[<path>]` | Per project: `open_files`, `active_file`, breakpoints and watches, `bottom_panel_hidden`, plus the plugin's own settings beside them (for .NET: `configuration`, `startup` (profile name or `project:<path>`), `run_profiles` (launch profile per project); for Node.js: `script`; for Go: `startup` (the main package's folder in the module, `.` for the module's own) and `configuration` (`Debug` or `Release`); for Rust: `startup` (`package/binary`, or `example:package/example`) and `configuration` (`Debug` or `Release`)). |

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
next start. The watcher tells the model when files change (`files_changed`), so the Node.js model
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
   last change. To keep the server's view the disk's, `workspace/live_diagnostics.rs` and
   `code_intelligence.rs` tell it what the watcher saw (`workspace/didChangeWatchedFiles`),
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
    R->>X: ListDirectory / OpenProject / CloseProject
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
  the messages, as `Tunnel` / `Tunnelled`, inside its connection. `transport.rs` holds both
  ways: `spawn_connection`, and the `Host`'s `Transport`, which is `Ssh` or `Tunnel`; nothing
  above it tells them apart. `Hosts` (`hosts.rs`) keeps one `Host` per machine.
- With protocol 3, each desktop keeps a separate set of tabs. A `Replica` applies
  switches, moves and closes immediately, using document IDs so earlier requests
  can still be in flight. It keeps the last order received from the host to apply
  incoming text deltas, then reapplies any pending actions. A conflicting edit
  can cancel a close. The client remembers the file paths and active file for
  reconnects and sends `RestoreFiles` on attachment.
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
- **Text:** an editor's change is sent as a delta against the document's version. When
  another frontend changed it first, the whole text is resent.
- **Passwords:** ssh runs without `BatchMode`, with `SSH_ASKPASS` set to code-code itself. That
  helper (`askpass.rs`) sends ssh's prompt to the code-code that started ssh over a local port
  with a token; the engine emits `Event::Ask` with a `Question`, the window asks it in the
  palette's place (hidden typing for a secret; a flow waiting there goes on after it) and the
  answer goes back to ssh. `serve` declines.
- **Connecting** (`connect.rs`): a code-code running there is found through its `remote.json`,
  read with the command of the shell the probe found, and reached with `ssh -W` to its port.
  When none runs, ssh runs `code-code --remote-stdio` (quoted for that shell), which starts
  one. When that shell says there is no such program, the flow asks where code-code is there;
  `Hosts` keeps it per machine and the machine's projects save it. A password typed for the
  first ssh is reused by the next ones once ssh got in with it.
- **Serving:** `RemotePlugin::serve` runs in every code-code (window or `serve`). It listens on
  `127.0.0.1` and writes the port and a token to `remote.json` (private to the user), where
  other machines (through ssh) and the relay find them.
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
