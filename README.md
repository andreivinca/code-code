# code-code

[Website, interactive demo and guides](https://andreivinca.github.io/code-code/)

A minimal, fast Visual Studio-style IDE for .NET solutions, Node.js packages, Go modules,
Cargo packages and SQL databases. It's written in Rust on
[GPUI Kit](https://gpui-kit.com) (Zed's GPU UI framework). Each kind of project is a
plugin. C# code intelligence comes from Microsoft's Roslyn language server, TypeScript and
JavaScript code intelligence from TypeScript's. The desktop app runs on Windows, Linux and
macOS. The [Android companion](https://andreivinca.github.io/code-code/#mobile) connects over SSH.

![code-code debugging a .NET project with Program.cs paused at line 6, local variables below the editor, projects and agent chat on the left, and Solution Explorer on the right](docs/code-code-dotnet-debug.png)

`code-code tui` shows the same IDE in a terminal, over ssh too: projects, chats, tabs, terminals
and the debugger ([guide](docs/user-guide.md#in-a-terminal)).

![code-code in a terminal with the same .NET project: projects and other machines on the left, the agent chat beside them, Program.cs with a breakpoint at line 6 over a terminal, and Solution Explorer on the right](docs/code-code-terminal.png)

## What works

- Opens `.sln`, `.slnx` or a project file as a .NET project (`File > Open .net Solution`,
  or pass the path), a folder with a `package.json` as a Node.js package, one with a `go.mod`
  or `go.work` as a Go module, one with a `Cargo.toml` as a Cargo package or workspace, and
  any other folder as a folder project (**+** > Open Folder): its files, git, search and terminals.
- **SQL databases** — choose **+** > **Add SQL Server...** in Projects to connect to PostgreSQL
  or Microsoft SQL Server. Browse tables, run a query with Ctrl+Enter and inspect the results.
  [Try Orbit SQL in your browser](https://andreivinca.github.io/code-code/demo.html?sql) with an
  in-memory PostgreSQL database and sample data.
- **Projects** panel on the left: each opened solution or folder is a project with its own open files, terminals, running apps,
  Solution Explorer and run settings. Switching keeps everything alive in the
  background; each row shows its kind's icon, its branch, and labels for a project
  that is **Running**, **Building** or has an **Agent** at work. Projects
  load on first selection and are restored on start.
- Right panel with these tabs:
  - **Solution Explorer**: solution folders, projects, files with file-type
    icons (VS-style nesting, `bin`/`obj`/`node_modules` hidden), startup
    projects in bold, context menus.
  - **Search** (Ctrl+Shift+F): search all the solution's files as you type,
    with match case, whole word and regex; results grouped by file; F4 /
    Shift+F4 step through them.
  - **Changes** (git repositories only): the changed files as a folder tree
    with their status; click one to see its diff against HEAD, or right-click it (or a folder)
    and **Revert** to undo its changes (a new file is deleted).
- **Go to File** (Ctrl+P): fuzzy file finder, like VS Code's.
- **Command palette** (Ctrl+Shift+P): every command by name, with its key.
- **The Lead** (far left): one chat per machine with the coding agents leading the work on
  that machine (Claude orchestrating the projects, say), working in its home folder. The
  agents run in agent-chat's host on that machine, so they go on with the window closed.
  When you return to the window after at least 30 seconds away, remote chats check
  their connection once and refresh the selected conversation. If the host stays
  silent for 5 seconds, the chat reconnects without resending your message. SSH may
  ask for a password. If you cancel, use **Reconnect** on the machine when you're ready.
- **Other machines** (**+** in the Projects panel's header > Add Remote code-code Machine...):
  another machine's code-code, reached over ssh like VS Code's Remote-SSH. The Projects panel
  is a tree that follows the Lead: the projects of the machine whose Lead you see, kept in step
  with the ones it has open, then each machine it added, with the computer's name (`user@host`)
  and a button that shows its Lead in the Lead panel, to talk to. Expanded, a machine shows its
  projects and the machines it added, whose projects and Leads you can go on to through it (`../buildbox`, two hops away), with no keys copied anywhere. **Back** in the
  Projects header goes one step up. Its projects run there. Each client keeps its own
  file tabs and cursor positions. Edits, terminals, builds and debugging are shared.
- **Chat with coding agents** (the chat button on a project's row, or **View: Toggle Chat**):
  a Chat panel right of the Projects panel with the project's conversation with Claude Code,
  Codex or another agent working in its folder: streaming answers, tool calls, approvals and
  questions, a composer with files, images, `/` commands and `@` mentions, the model picker
  and find (Ctrl+F). Click the dots in the title bar to search active and closed threads across
  open projects. Hold Ctrl and press Tab or Shift+Tab to cycle through active threads.
  Release Ctrl to switch to the highlighted thread and its workspace. Click **×** to close a thread.
  The **+** to the right of the dots starts a thread in the current project.
  The agents run in agent-chat's host on the project's machine, so for a project
  of another machine only messages and events cross the network and typing never waits for
  it. The chat comes from agent-chat, which takes it from
  [Agentloft](https://github.com/agentloft/agentloft) (Apache-2.0).
- **Go to Definition** (F12, Ctrl+click) in C# files of a .NET project, across the
  solution and into decompiled framework source, from the Roslyn language server
  (installed with `dotnet tool install` on first use); in TypeScript and JavaScript files
  of a Node.js package from TypeScript 7's language server (installed with npm on first use);
  in Go from gopls (installed with `go install`) and in Rust from rust-analyzer (added with
  `rustup component add`).
- **References** wherever Go to Definition works: a row above each type and member with how
  many places use it, an eye beside it (or Shift+F12) that lists them all, and
  `find_references` for agents.
- **Live errors for agents**: `get_diagnostics` answers what the language server finds wrong
  in the code right after a change (file, line, message), with no build, in C#, TypeScript,
  Go and Rust; `wait_for_events` reports when the counts change.
- **Node.js packages**: the run toolbar picks a `package.json` script; F5 runs it with the
  package's manager (npm, pnpm, yarn or bun, from `packageManager` or the lock file), after
  installing the dependencies when `node_modules` is missing, under
  [js-debug](https://github.com/microsoft/vscode-js-debug) (VS Code's JavaScript debugger,
  downloaded on first use), which follows every Node.js process the script starts. Build
  runs the `build` script; TypeScript errors in its output are links.
- **Go modules**: the run toolbar picks a `main` package and Debug/Release; F5 builds it with
  `go build` and runs it under [Delve](https://github.com/go-delve/delve) (installed with
  `go install` on first use). Build builds every package (`./...`); compile and `vet` errors
  are links.
- **Cargo packages and workspaces**: the run toolbar picks a binary or an example and
  Debug/Release; F5 builds it with `cargo build` and runs it under
  [CodeLLDB](https://github.com/vadimcn/codelldb) (downloaded on first use), stopping on
  panics. Build builds the workspace, the startup program or a package; errors and warnings
  are links.
- Editor tabs with syntax highlighting (tree-sitter), find/replace (Ctrl+F),
  keeps each file's BOM and line endings, reloads files changed on disk by
  other tools (unless you have unsaved edits).
- Status bar with the git branch: click it to switch branches or to open
  another git worktree of the repository as a project (searchable).
- Run toolbar: one chip for what runs and how (startup from `.slnLaunch` /
  `.slnLaunch.user` profiles and startable projects, launch profile
  (http/https) per project, Debug/Release), Run and Debug buttons, and Stop /
  Restart and stepping while something runs.
- F5 builds the startup projects (one parallel build through a generated
  `.vs/code-code/startup.slnf`) in a **Build** terminal tab, then starts each
  project with `dotnet run --no-build` and its launch profile in its own tab,
  and opens the browser once the app accepts connections (if the profile asks).
- **Debugger** (through [netcoredbg](https://github.com/Samsung/netcoredbg),
  shipped in the release packages, downloaded on first use otherwise): F5 starts the apps under it, Ctrl+F5
  without. Breakpoints (click the left margin or F9, remembered per solution),
  Continue, Break All, Step Over / Into / Out, the call stack and expandable
  locals and watch expressions in a **Debug** tab of the terminal panel (with
  **Call Stack**, **Locals** and **Watch** tabs at its bottom), the current statement highlighted in the editor,
  and stopping on exceptions the app's code leaves unhandled.
- Terminal panel at the bottom with tabs: **+** opens a new shell (PowerShell
  on Windows, `$SHELL` elsewhere) in the solution folder; full colors,
  scrollback, selecting and copying with the mouse, paste. Double-click a build error line to jump to it. While
  debugging it also has a **Debug** tab.
- Remembers the open projects and, per project, the configuration, startup
  selection, open files and breakpoints.

## Shortcuts

| Key | Action |
| --- | --- |
| Alt+M / Alt+P / Alt+C / Alt+E / Alt+T / Alt+R | Go to the Lead / Projects / Chat / editor / terminals / right panel; again hides it (Ctrl+Option on macOS) |
| Alt+H / Alt+J / Alt+K / Alt+L | Go to the panel to the left / below / above / to the right |
| F5 | Start under the debugger, or Continue when paused |
| Ctrl+F5 | Start without debugging |
| Shift+F5 | Stop |
| Ctrl+Shift+F5 | Restart |
| F9 | Toggle breakpoint |
| F10 / F11 / Shift+F11 | Step over / into / out |
| Ctrl+Shift+B | Build solution |
| Ctrl+S / Ctrl+Shift+S | Save / Save all |
| Ctrl+Shift+O / Ctrl+O | Open solution / file |
| Ctrl+P | Go to File |
| Ctrl+Shift+P, F1 or Alt+X | Command palette |
| Ctrl+F | Find and replace in the current file; find in a file's changes |
| Ctrl+Shift+F | Search in all files |
| F4 / Shift+F4 | Next / previous search result |
| Ctrl+Shift+E / Ctrl+Shift+G | Show Solution Explorer / Changes |
| Ctrl+F4 | Close tab |
| Ctrl+N (⌘N on macOS) or Alt+N | New thread, like the + in the title bar |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous active thread |
| Alt+S | List the active threads |
| Ctrl+PageDown / Ctrl+PageUp | Next / previous tab of the panel with the keyboard |
| Alt+Left / Alt+Right | Navigate back / forward through editor locations in the current project |
| Alt+1 … Alt+9 / Alt+Up / Alt+Down | Show a machine's 1st…9th project (numbered on their tiles while Alt is held) / choose the previous / next machine |
| Ctrl+` / Ctrl+Shift+` | Toggle terminal panel / new terminal (Alt+Shift+T too) |
| Ctrl+[ | Select the current file in Solution Explorer |
| F2, Ctrl+C, Ctrl+V, Delete | In Solution Explorer: rename, copy a file, paste it, delete |

## MCP server (for coding agents)

While code-code runs it serves [MCP](https://modelcontextprotocol.io) on
`http://127.0.0.1:47811/mcp` (Streamable HTTP, localhost only; ☰ > File > Copy
MCP Server URL). The port is `mcp_port` in `%APPDATA%\code-code\state.json`, or a free one
while another program has it.

| Tool | What it does |
| --- | --- |
| `list_projects` | Open projects with path, git branch and idle/building/running |
| `get_status` | Run options and what start runs, open files, terminal tabs |
| `build` | Build the whole project or what start runs; returns errors/warnings with file, line, column |
| `get_build_errors` | Errors and warnings of the last build |
| `start` / `restart` / `stop` | Ctrl+F5 (F5 with `debug: true`) / Ctrl+Shift+F5 / Shift+F5 |
| `get_terminal_output` | Text of a terminal tab (an app's console, the build, a shell) |
| `list_terminals` | All bottom-panel tabs, stable IDs, input capabilities and Debug sections |
| `open_terminal` / `close_terminal` | Open a shell or close a terminal and its process tree |
| `execute_terminal_command` / `send_terminal_input` | Submit commands, interactive text, or control characters to a live terminal |
| `paste_terminal_image` | Paste an image into a terminal (saved as a file there, its path pasted), as Ctrl+V does |
| `select_terminal` / `rename_terminal` / `move_terminal` / `set_bottom_panel_visibility` | Select, rename or move a tab, or show/hide the bottom panel |
| `select_terminal_text` / `get_terminal_selection` | Select lines of a terminal's output / read what the user selected |
| `set_run_options` | Choose the run menu's options (.NET: startup, launch profile, configuration; Node.js: script; Go: startup package, configuration; Rust: startup binary or example, configuration) |
| `create_startup_configuration` | .NET plugin: save a named startup profile for one or more runnable projects |
| `open_project` | Open a solution, a Node.js package, a Go module, a Cargo package or a git worktree folder as a project and show it |
| `list_worktrees` | The git worktrees of a project's repository |
| `switch_worktree` | Replace a project with its counterpart in an existing Git worktree |
| `open_file` | Show a file at a line/column, switching to its project |
| `navigate_back` / `navigate_forward` | Navigate one project's editor history; return the location and available directions |
| `reveal_in_explorer` | Select a file (the active one by default) in the explorer, as Ctrl+[ does |
| `set_breakpoints` / `list_breakpoints` | Breakpoints of a file / of the project |
| `get_debug_state` | Running or paused; where, why, call stack, locals and watches |
| `continue` / `step` / `pause` | F5 / F10, F11, Shift+F11 / Break All |
| `evaluate` | A C# expression in a frame of the paused app |
| `add_watch` / `remove_watch` / `get_watches` | Watch expressions and their values in a frame of the paused app |
| `create_file` / `create_folder` | Add File / Add Folder |
| `rename` / `move` / `copy_file` / `delete` | Rename, drag into a folder, Copy and Paste, Delete |
| `read_file` / `edit_file` / `write_file` | Read a file as the editor has it; change it as typing does, live in every window |
| `save_file` / `save_all` / `close_file` / `move_file_tab` | Ctrl+S, Save All, close a tab, move a tab |
| `reload_file` | Read an open file again from disk, after `save_file` found it changed there |
| `set_file_view` | Show a Markdown or SVG file's tab as its source or rendered |
| `search_files` | The Search panel: text, whole word or regex in the project's files |
| `get_file_outline` / `search_symbols` | A file's symbols with their lines / the project's symbols by name, from the language server |
| `get_hover` | The signature, type and documentation of the symbol at a place, as the editor's hover shows it |
| `get_diagnostics` | The errors and warnings the language server finds in the code now, without a build: what a change broke |
| `list_files` / `run_explorer_action` | The explorer tree with each row's menu / run a menu entry (build one project, Set as Startup) |
| `get_git_changes` | The Source Control panel's changes, optionally with diffs |
| `revert_git_changes` | Undo the changes of some files, as Revert in the Changes panel does (new files are deleted) |
| `list_branches` / `switch_branch` | The branch menu |
| `close_project` | Close a project, as Remove Project on its row does |
| `wait_for_events` | Wait for builds, apps, the debugger, saves, branch switches and changes in the live errors instead of polling |
| `get_editor_context` | The user's file, caret and selection, unsaved files, build and debugger state |
| `get_agent_instructions` / `open_agent_instructions` | The user's suggestions for agents / show their file in a tab |
| `list_chat_threads` / `send_chat_message` | A project's chat threads / send a coding agent a message, in the latest thread or a new one (in another folder with `folder`) |
| `get_chat_thread` / `stop_chat` | How a thread stands, its latest reply and transcript, waiting until the agent is done / stop the agent |
| `set_chat_thread` / `list_chat_models` | A thread's agent, model, effort, permission mode and title / the models and efforts an agent offers |
| `answer_chat_request` / `manage_chat_queue` | Answer the approvals and questions an agent waits on / change its queued messages |
| `retry_chat_turn` / `get_chat_agent_info` | Run a failed turn again / the agent's context, usage and status reports |
| `list_project_forms` / `test_project_form` / `create_project` | The projects added from a form (a SQL server) / try a server's connection / add it |
| `get_tree` / `refresh_tree` / `run_tree_action` | A SQL server's databases, tables, views, procedures, functions, columns, keys and indexes / read them again / Select Top 1000, Edit Top 200, Design, Script as... |
| `open_query` / `run_query` / `cancel_query` | Open a query tab / run SQL (or a query's selection) and read its results / stop it |
| `get_query` / `set_query_text` / `close_query` | An open query's text, results and whether it runs / replace its text / close it |
| `list_query_contexts` / `set_query_context` / `get_query_completions` | The databases a query runs in / choose one / what its autocomplete offers |
| `list_views` / `get_view` / `select_view` / `close_view` | Results, a table's rows and its design as grids / read one / show or close one |
| `edit_view` / `get_view_changes` / `apply_view_changes` / `refresh_view` | Edit a table's rows or design as the grid does / the statements it would run / apply them, all or none / read it again |
| `add_machine` / `edit_machine` / `list_machines` / `remove_machine` | Add another machine's code-code over ssh, and show its projects and Lead / change where one is reached / the machines added / remove one |
| `list_remote_directory` / `open_remote_project` | A folder of a machine added / open a project there; tools given its path then run there |
| `publish_artifact` / `list_artifacts` / `get_artifact` | Show the user a page the agent made, opened in their browser and reloaded with each new version / a thread's pages / read one |
| `copy_to_clipboard` | Put text on the user's clipboard, from any machine, as a terminal program's copy does |

The window adds tools for its own layout:

| Tool | What it does |
| --- | --- |
| `set_lead_panel_visibility` / `set_projects_panel_visibility` / `set_right_panel_visibility` / `set_editor_area_visibility` | Show or hide the Lead panel / the Projects panel / the right panel / the editor area (open files and terminals) |
| `select_right_panel_tab` | Show the Solution Explorer, Search or Changes in the right panel |
| `set_changes_layout` | Lay out the Changes panel as a tree or a list |
| `set_projects_view` | Search the Projects panel, and expand or collapse its machines |
| `show_lead` | Show this machine's Lead, or another machine's, in the Lead panel, and its projects in the Projects panel |
| `show_chat` | Show a project's chat in the Chat panel, at one of its threads, or hide it |
| `close_chat_thread` | Close an active thread of a project's chat (it leaves the active threads menu) |
| `open_in_browser` | Show an HTML file in this computer's browser, as Open in Browser above its tab does |

Those, and the tools that only change what a project shows (`open_file`, navigation,
`reveal_in_explorer`, selecting and moving tabs, the bottom panel), are UI tools: they help the
user follow what an agent does, and the work never needs them. Their description starts with
`UI tool: `. See [docs/mcp.md](docs/mcp.md#ui-tools).

Tools take an optional `project` (name, git branch or solution path); the
default is the project shown in the IDE. `project: "@lead"` is this machine's
Lead, the chat left of the Projects panel, for the chat tools. `machine` (a host of `list_machines`) runs a
call on that machine: `project: "@lead", machine: "workpc"` is workpc's Lead.

The server tells agents how to use it, then adds the user's own suggestions from
`agent-instructions.md` in code-code's config folder: ☰ > File > Open Agent
Instructions (or **MCP: Open Agent Instructions** in the command palette) opens it
in a tab, starting it with code-code's default suggestions.

Without a UI, `code-code serve [path/to/YourSolution.slnx]` runs code-code
as a service piloted through MCP: the same projects, builds, apps, terminals
and debugger, until Ctrl+C or `code-code stop`. `build`, `start` and `restart` wait
for the build to finish (`wait: false` returns at once).

Clients that connect over HTTP:

```sh
claude mcp add --transport http code-code http://127.0.0.1:47811/mcp
```

```json
{ "mcpServers": { "code-code": { "url": "http://127.0.0.1:47811/mcp" } } }
```

`code-code context [project]` prints `get_editor_context` as JSON, for agents'
hooks that run a command before each prompt.

Clients that only launch servers as commands use the stdio bridge, which
relays to the running code-code:

```json
{ "mcpServers": { "code-code": { "command": "E:\\vsMini\\target\\debug\\code-code.exe", "args": ["--mcp-stdio"] } } }
```

## License

Apache-2.0 (`LICENSE`). The chat comes from [Agentloft](https://github.com/agentloft/agentloft)
(Apache-2.0), through agent-chat; see `THIRD_PARTY_NOTICES.md`.

## Install

Each [release](https://github.com/andreivinca/code-code/releases) has a package for Windows,
Linux and macOS: unpack it anywhere and run `code-code`. On Windows there is also an
installer, `code-code-<version>-x86_64-windows.msi`. It installs code-code for your user in
`%LOCALAPPDATA%\Programs\code-code`, with no administrator rights, and offers to add
code-code to the `PATH`, a Start menu shortcut and a desktop shortcut. A newer installer
replaces the installed code-code and keeps those choices; uninstall it from Windows'
Installed apps.

On Linux there is a headless package too (`…-headless.tar.gz`): the service and the terminal UI,
without the desktop and its libraries.

code-code says in its status bar when a newer release is out. On Windows, click it to
download the release's installer, then **Restart to update** to install it; `code-code update`
does the same from a terminal. Elsewhere the click opens the release's page.

## Run

| Command | What it does |
|---|---|
| `code-code [path]` | Opens the desktop app, or the terminal UI where there is no display |
| `code-code desktop [path]` | Opens the desktop app |
| `code-code tui [path]` | Opens the terminal UI |
| `code-code serve [path]` | Runs without any UI, for agents, other machines and the phone |
| `code-code status` / `code-code stop` | Shows / stops the code-code running on this machine |

One code-code runs per machine and every UI shows that one: a UI starts it when none runs. One
that a UI started ends with the last UI, one started with `serve` goes on.

## Build

Requires Rust (stable); on Windows also the MSVC build tools + Windows SDK, on
Linux a Vulkan driver and a Wayland or X11 session. Users of the built app need
the .NET SDK for .NET solutions, Node.js and its package manager for Node.js packages, Go for
Go modules, Rust (with rustup for rust-analyzer) for Cargo packages, and `git` for the
Changes panel.

```sh
cargo run --release -- path/to/YourSolution.slnx
cargo test
```

The chat's agents run in `agent-chat-host` (`crates/agent-chat/host`), which the same build
puts beside code-code in `target/`. code-code finds it beside its own executable, else on the
`PATH`; on another machine, beside that machine's code-code, so install both there.

Diagnostics: `code-code --dump <solution>` prints what the solution parser sees.
