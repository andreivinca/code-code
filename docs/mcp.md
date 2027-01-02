# MCP server

While code-code runs it serves the [Model Context Protocol](https://modelcontextprotocol.io) so
coding agents can drive the F5 loop: build and read errors, start and stop apps, read their
output, and debug them: breakpoints, stepping, call stack, locals and expressions.

It serves the same tools whichever UI shows it, or none (D-38): `code-code serve [path]` runs the
engine and the MCP server only, opening `path` (else the projects of the last session), until
Ctrl+C or `code-code stop`. The desktop and the terminal UI show that one, and start it when none
runs. While no UI is open everything the tools do works the same; URLs an app asks to open in the
browser are printed instead.

## Connecting

- **Endpoint:** `http://127.0.0.1:47811/mcp` (Streamable HTTP, JSON responses).
  ☰ > File > Copy MCP Server URL copies it.
- **Port:** `mcp_port` in `%APPDATA%\code-code\state.json`. If another program has the
  port, code-code takes a free one for that run: the status bar and `code-code status` show it.
  An agent set up with the fixed address then does not reach it; one that uses the stdio bridge
  does, since the bridge asks where code-code is for each request.
- **Stdio bridge:** `code-code --mcp-stdio` relays newline-delimited JSON-RPC from stdin to the
  running code-code, for clients that only launch servers as commands. The bridge retries
  individual `initialize` and `tools/list` requests briefly on transport failures or while
  a thread's workspace is unavailable. It never replays tool calls or batches. Check whether
  an interrupted operation completed before repeating it. Transport errors are recorded in
  `mcp.log` beside `state.json` without request or response bodies. It tells code-code the folder it was
  started in (each request gets `_meta["code-code/folder"]`) and, started with `--thread <id>` as
  the chat starts it for each thread, the thread (`_meta["code-code/thread"]`). When the thread is
  one a project's chat started in another folder, or else a project of this machine holds that
  folder (the agent is one of that project's chat), calls act on that project (see
  [Choosing the project](#choosing-the-project)), the handshake's instructions say which project
  it is (with what its plugin adds: a SQL server's engine, address, login and default database),
  and `tools/list` holds only the tools the project takes: file, git and symbol tools for projects
  of files, build, run and debug tools for ones with a run menu, tree, query and view tools for
  ones whose plugin has them, and only its own plugin's tools. The other tools still answer when
  called by name. The Lead works in no project and gets everything.
- **Chat:** every agent the chat starts gets the stdio bridge as its `code-code` MCP server,
  from the `code-code` installed beside `agent-chat-host`; nothing needs registering. A
  `code-code` registered in the agent's own settings as well may show up twice; remove it.
  If a session started while the IDE was unavailable, send `/reconnect` alone in the chat
  once the agent and its background tasks are idle. The host closes that agent process.
  Your next message resumes the thread with new MCP connections.

```sh
# Claude Code
claude mcp add --transport http code-code http://127.0.0.1:47811/mcp
```

```json
{ "mcpServers": { "code-code": { "url": "http://127.0.0.1:47811/mcp" } } }
```

```json
{ "mcpServers": { "code-code": { "command": "E:\\path\\to\\code-code.exe", "args": ["--mcp-stdio"] } } }
```

Supported protocol versions: `2025-06-18`, `2025-03-26`, `2024-11-05`.

## Agent instructions

The handshake's `instructions` are made for the caller, who is one of three:

- **an external client** (a Claude Code in a terminal, an HTTP client, or a bridge with no
  `--thread`): the facts of the tools, and of the project its folder is in, when it is one. No
  advice on how to work;
- **a project's agent** (a thread a project's chat started): the same, with the workspace its
  thread works in (its folder, and for a worktree its branch and the commit it started from). It
  carries out its task there, and reports what came of it with `report_result`;
- **the Lead's agent** (a thread the Lead's chat started): the same facts, then how to hand a
  project's work to that project's agent (`send_chat_message` with `new_thread`, follow-ups to the
  same `thread_id`) and end its turn until it is woken ([Working together](#working-together)). A thread it starts, of a
  project or of another machine's Lead, runs in `auto` unless its call gives a
  `permission_mode`, so it doesn't wait for approvals the user, who talks to the Lead, does not see.

Both kinds of agents of a chat are told how sending work to another thread wakes them, those of a
project with files that they test it with `run_tests`, and any
caller working in a project hears of the project's memory, with its notes in a line each
([Project memory](#project-memory)).

The chat's host says who a thread's agent is. When an explicit thread cannot be resolved,
discovery returns error `-32002` so clients don't cache another project's tools.
Only what the caller can use is described: the build and terminal paragraphs go when no project's
plugin builds or has terminals.

The user's suggestions for agents follow, as written: `agent-instructions.md` in code-code's config
folder (`%APPDATA%\code-code` on Windows, `~/.config/code-code` on Linux), read again for each
session. ☰ > File > Open Agent Instructions (or the command palette's **MCP: Open Agent
Instructions**) opens it, writing an empty one first. `get_agent_instructions` returns `path`,
`text` (the user's suggestions), `instructions` (all the handshake says to this caller) and
`retired`.

Earlier versions wrote their default suggestions (delegate project work to a project's agent) to
the file. A file that is still an unchanged copy of them is `retired`: no agent is given it, since
the Lead's instructions now say it, to the Lead alone. A file the user changed is given as it is;
nothing is changed on disk.

## Choosing the project

Most tools take an optional `project`: a project's **name**, its **git branch** or its
**path** (solution file or folder). Without it, a call through the stdio bridge from an agent of a
project's chat (a thread the chat started in another folder, or one working in a folder of a project
of this machine) acts on that project; any other call acts on
the project shown in the IDE, in its original checkout. The agent of a thread that works in a
workspace of its own (a worktree, or a model its plugin made for it) acts on that workspace when it
names its project or none, whatever the IDE shows; a path outside that workspace (a file of the
original checkout, a copy's or a move's destination) is refused before anything changes. Once
the project its thread works in is closed, its calls fail rather than act on another project.
Nothing a tool does for it changes what the user sees. A call with a `path` or a `machine` chooses as described below. A name shared by
several worktrees is rejected with the list of paths to use instead. Projects that are listed
but not loaded yet are loaded on demand (without switching the UI).

`project: "@lead"` is the machine's Lead, the left panel's chat with the coding agents leading
the work on that machine, in its home folder; it is in no project. The chat tools
(`list_chat_threads`, `send_chat_message`, `get_chat_thread`, `stop_chat`) take it, and
`wait_for_events`, for what happens in no project; the tools of a project's workspace do not.

`machine` (a host of `list_machines`) runs a call on that machine, as if it were called there:
`project` then names one of that machine's projects, or `"@lead"` for its Lead. So
`send_chat_message` with `project: "@lead", machine: "workpc"` talks to the agents leading the
work on workpc. Every tool that acts on a project takes it.

`open_project` and `list_projects` return a canonical `path` to use as `project` in later calls. On Windows, either slash style, case differences, trailing separators, and `.`/`..` segments are accepted consistently. For example, `E:/repo/App.slnx` and `E:\repo\App.slnx` identify the same open project. Unix paths remain case-sensitive.

## Tools

| Tool | Arguments | Result |
| --- | --- | --- |
| `list_projects` | none | Each project's name, path, kind (`dotnet`, `nodejs`, `go`, `rust` or `folder`), branch, `host` (the machine a remote project runs on, else `null`), `tests_of` (`computer`, `root` and `branch`, when it is a copy another machine sent to run its tests on; such a copy has no chat), active/loaded flags and state (`idle`, `building`, `running`, `not loaded`). |
| `get_status` | `project` | Project path and kind, status text, `language_server` while the project's language server starts, loads or indexes (`language`, `work`, `message`, `percentage`), open files, terminal tabs (including stable IDs and input capabilities), `bottom_panel` (all tabs and Debug sections), `navigation` (current location and available history directions), and `run`: its `state`, what it `starts`, `how`, the run menu's `options` (each section with its choices, `id`, `label`, `selected`), the plugin's `details` (for .NET: solution, startup projects, `project_details`, `launch_profile_details`; for Node.js: `package`, `package_manager`, `script`, `scripts`, `dependencies_installed`; for Go: `module`, `main_packages`, `startup`, `configuration`, `go`; for Rust: `workspace_root`, `target_dir`, `packages` with their `programs` (binaries and examples, each with its `choice` id), `startup`, `configuration`, `cargo`) and the last build's counts. |
| `build` | `project`, `target` (`all` or `startup`), `rebuild`, `severity` (`all`, `error` or `warning`; default all), `max_diagnostics` (default 200), `wait` (default true), `timeout_seconds` (default 600) | Build report (below). |
| `get_build_errors` | `project`, `severity`, `max_diagnostics` | Build report of the last build. |
| `find_tests` | `project`, `group` and `match` (only the tests of that group, or whose names have that text), `refresh` (default false: those found before), `wait` (default true), `timeout_seconds` (default 600) | The project's tests without running them: `state` (`found`, `queued`, `searching`, `failed`), `count`, `groups` (each a package, class or file, with its `count` and `tests`), `found_at_ms` and `failure`, why not all were found. A file whose tests are not known has the `count` null. More than 200 tests are only counted, unless a `group` or a `match` is given. See [Testing](#testing) for what finding them takes. |
| `run_tests` | `project`, `command` (default the one chosen for the project, else the usual one of its kind, see [Testing](#testing)), `group` and `test` for only those of the tests `find_tests` found; or `again` (a `run_id`) with `failed` or `test` for only some of its tests; `on` (`here`, or a [test machine](#test-machines); default the one they ran on last, or that was chosen since) | Saves the documents and runs the command in the project's folder, or on a test machine on a copy of its files as they are, once the runs asked for before it on that machine ended. Returns at once: `run_id`, `state` and `wakes_you`. Only some of a run's tests run again when its command is a plain one of those. |
| `list_test_runs` | `project` | `runs`, those that wait or run and the last 20 that ended, each with `run_id`, `state` (`sending`, `queued`, `running`, `passed`, `failed`, `stopped`, `not_started`, `interrupted`), `on` (the test machine; null on the project's own), `command`, `passed`, `failed`, `ignored` and `expected`; `commands`, those known to test the project; `command`, the one that runs unless a run names another; `tests_run_on`, the machine chosen for it; and `copies_on`, the test machines that keep a copy of the project (`delete_test_copy`). |
| `get_test_run` | `project`, `run_id` (default the last asked for), `lines` (default 0), `wait` (default false), `timeout_seconds` (default 600) | As `list_test_runs`, with `exit_code`, `took_ms`, `failures` (at most 50: `group`, `name`, `details`, each cut to its start) and `reason`, the end of the output when it failed and no test did. `lines` adds `output`, the last lines printed. |
| `stop_test_run` | `project`, `run_id` (default the last asked for) | Ends the run with all it started, or takes it out of the queue. |
| `choose_test_machine` | `project`, `on` (required: `here`, or a [test machine](#test-machines)) | The project's tests run there from now on, whoever runs them. Remembered. Returns `tests_run_on`. |
| `delete_test_copy` | `project`, `on` (required: a [test machine](#test-machines) of `copies_on`) | Deletes the copy of the project that machine keeps, with what its builds left in it. Refused while the project's tests run there. The runs and their reports stay. Returns `deleted_on`. |
| `choose_test_command` | `project`, `command` (required), `replaces` (the added command it takes the place of) | The project's tests run with this command from now on, unless a run names another. A new one is added to the project's commands. Remembered. Returns `command` and `commands`. |
| `remove_test_command` | `project`, `command` (required) | Takes an added command out. When it was the one chosen, the usual one of the project's kind runs again; that one cannot be removed. Returns `command` and `commands`. |
| `start` | `project`, `options`, `debug` (default false), `wait`, `timeout_seconds` | Ctrl+F5, or F5 with `debug`: the apps run under the debugger. Optionally choose run options in the same call (as `set_run_options`); choices are remembered. With `wait`, returns after the build: either the apps are running or the errors. |
| `restart` | `project`, `options`, `debug`, `wait`, `timeout_seconds` | Validate optional run options, then stop and start. |
| `stop` | `project` | Ends the build and all started apps; returns the build report. |
| `get_terminal_output` | `project`, `terminal` (id, unique title or terminal index; default the selected tab), `tail_lines` (default 200, 0 = all) | Tab metadata, total line count and text, including scrollback. Reading `panel:debug` returns its selected section's text plus `debug`, a cached snapshot of call-stack, locals and watch rows. |
| `list_terminals` | `project` | Every bottom-panel tab, including Debug and its sections. Returns `visible`, `active_tab` and `tabs`; each tab includes `id`, `title`, `kind`, `selected`, `running`, `exit_code`, `accepts_input` and `closable`. Terminal tabs also have `index` and `initial_cwd`; Debug has `sections` and `active_section`. |
| `open_terminal` | `project`, `title`, `cwd`, `command`, `select` (default true) | Opens a default shell; `cwd` defaults to the project folder and relative paths resolve from it. Returns the new terminal's metadata and stable `id`. Optional `command` is submitted immediately. `select: false` keeps an existing selection. |
| `select_terminal` | `project`, `terminal` (required), `section` (Debug only: `call_stack`, `locals`, `watch`) | Shows/selects the tab and switches to its project. Returns selected-tab metadata. |
| `close_terminal` | `project`, `terminal` (required) | Closes the tab and terminates its process tree/debug target, like the UI close button. Returns `closed` metadata and `bottom_panel`. Debug itself is not closable; use `stop` to end debugging. |
| `execute_terminal_command` | `project`, `terminal`, `command` (both required) | Sends the command followed by Enter to the existing live PTY. Returns metadata plus `submitted: true` and `bytes_written`. Execution is asynchronous; read output separately. |
| `send_terminal_input` | `project`, `terminal` (required), `text`, `press_enter` (default false) | Sends raw UTF-8/control characters; no implicit newline unless requested. Give text or `press_enter: true`. Returns submission metadata. |
| `paste_terminal_image` | `project`, `terminal`, `image_base64` (required), `extension` (default `png`) | Pastes an image as Ctrl+V does: saves it as a file on the machine the terminal runs on and pastes its path, which Codex and Claude Code take as the image. Returns the tab and `path`. |
| `move_terminal` | `project`, `terminal`, `to` (both required: a zero-based terminal index) | Moves the terminal's tab there, as dragging it does; the same tab stays selected. The Debug tab has a fixed place. Returns the full listing. |
| `rename_terminal` | `project`, `terminal`, `title` (both required) | Renames a terminal without changing its ID/process. Titles must be one line without control characters; duplicate titles require IDs for lookup. |
| `select_terminal_text` | `project`, `terminal`, `first_line` (both required), `last_line` (default `first_line`), `copy` (default false) | Selects whole lines of the output, highlighted and scrolled into view as if dragged over. Lines are 1-based from the first line of the full output, as `get_terminal_output` counts `total_lines`. `copy` also puts them on the clipboard when a window of the machine the terminal runs on is open. Returns metadata plus `selection` (the text). Not for Debug. |
| `get_terminal_selection` | `project`, `terminal` (default the selected tab) | Metadata plus `selection`: the text the user (or `select_terminal_text`) selected, `null` when none. |
| `set_bottom_panel_visibility` | `project`, `visible` (required boolean) | Shows/hides the project's bottom panel without stopping or closing anything. Returns the full listing. |
| `set_run_options` | `project`, `options` (required object: section title → choice id or label) | Sets the run menu's choices, as the toolbar does, without starting anything; all or nothing. The sections and choices are in `get_status` `run.options`. For .NET: `Startup` (a startup profile, or a runnable project by name or file path), `Launch profile`, `Configuration` (existing ones such as Debug/Release). For Node.js: `Script` (a `package.json` script). For Go: `Startup` (a `main` package, by its folder relative to the module, `.` for the root) and `Configuration` (`Debug`, `Release`). For Rust: `Startup` (a binary or example: its id `package/name` or `example:package/name`, its label, or its name) and `Configuration` (`Debug`, `Release`). Returns the new status. |
| `create_startup_configuration` (.NET plugin) | `project`, `name` (required), `startup_projects` (required array of runnable project names or file paths), `select` (default true) | Creates a named startup profile in `<solution>.slnLaunch` and adds it to the toolbar. Returns the new status plus `created` (profile name) and `launch_file` (saved path). Existing shared/user profiles are preserved; duplicate names, ambiguous names, duplicate/invalid projects, and malformed existing files are rejected. Does not start apps. |
| `open_project` | `path` (required) | Adds a file or folder with the plugin that claims it (`.sln`/`.slnx`/project files: .NET; a folder with a `package.json`: Node.js; with a `go.mod` or `go.work`: Go; with a `Cargo.toml`: Rust), or another folder as a folder project, and shows it; activates an already-open entry. Returns `action` (`added` or `activated`) and its canonical `path` to pass as `project`. Keeps other project entries open. |
| `list_worktrees` | `project` | The git worktrees of the project's repository: path, branch, and the project open for it, if any. |
| `switch_worktree` | `project`, `worktree` (required root path from `list_worktrees`) | Replaces the chosen project entry with the same solution/project file or folder at the same relative location in an existing registered worktree. Reuses an already-open target and removes the source entry. Rejects unsaved files or active builds/apps; saves the old session and closes its terminals. Does not modify Git branches or create worktrees. Returns `mode: "replace"`, `changed`, `reused_existing`, `previous_path`, `worktree`, and the target's canonical `path` for subsequent calls. |
| `open_file` | `path` (required), `line`, `column`, `project` | Shows the file at the requested one-based line and column in the calling client. Without an associated client, the last active editor or viewer for the workspace receives the jump. The host editor handles it when there is no active remote target. |
| `navigate_back` / `navigate_forward` | `project` | Alt+Left / Alt+Right within that project's editor history. Defaults to the selected project; specifying a project selects it first. Returns `moved`, `location` (`path`, 1-based `line` and character `column`, or null), `can_go_back`, and `can_go_forward`. Empty history returns `moved: false`. Histories are separate for every project. |
| `reveal_in_explorer` | `path` (default: the active file), `project` | Selects the file in the explorer, its folders opened and its row scrolled into view, as Sync with Active Document (Ctrl+[) does, and switches the UI to its project. Returns `revealed` (the file) and `project`. |
| `open_test` | `test` (required, a test's name), `run_id` (default the last asked for), `project` | Shows the details of that test in an editor tab, as clicking it in the Tests panel does: how it ended in the run, where it failed and what it printed, and then how it ends in the runs to come. One that is not in the last run but was found shows too. Returns `run_id`, `group` and `test`. |
| `open_test_output` | `run_id` (default what was asked for last and printed something, a run or a search for the tests), `project` | Shows what the command of that run printed, and goes on printing, in an editor tab, as **Show Output** in the Tests panel does. The tab then shows the output of the runs to come. Returns `run_id`. Read it yourself with `get_test_run` and `lines`. |
| `set_breakpoints` | `project`, `path` (required), `lines` (required, 1-based; empty removes) | Replaces the file's breakpoints; running debuggers get them at once. Returns all breakpoints. |
| `list_breakpoints` | `project` | Each file with breakpoints and its lines. |
| `get_debug_state` | `project`, `frame` (default 0), `depth` (default 1), `wait` (default false), `timeout_seconds` (default 30) | Debug state (below). With `wait`, returns once an app pauses or debugging ends, or at the timeout. |
| `continue` | `project`, `depth`, `wait` (default true), `timeout_seconds` (default 30) | F5 while paused; returns the debug state once it pauses again or ends (or still runs at the timeout). When another app is still paused, that one is the paused app from then on, and the call returns at once with it. |
| `step` | `project`, `kind` (`over`, `into`, `out`; default over), `depth`, `wait`, `timeout_seconds` | F10 / F11 / Shift+F11; returns the debug state where it stops. |
| `pause` | `project`, `depth`, `wait`, `timeout_seconds` | Break All; returns the debug state once paused. |
| `evaluate` | `project`, `expression` (required), `frame`, `depth` | Value, type and members of an expression, in the paused app's language, in a frame of the paused app. |
| `add_watch` | `project`, `expression` (required), `frame`, `depth` | Watch an expression, as the Debug tab's Watch section does; saved with the solution. Returns the watches (below). |
| `remove_watch` | `project`, `expression` (required), `frame`, `depth` | Stop watching an expression. Returns the watches left. |
| `get_watches` | `project`, `frame` (default 0), `depth` (default 1) | The watched expressions and, while an app is paused, their values in a frame (below). |
| `create_file` | `path` (required), `project` | Creates an empty file (its folder must exist) and opens it in the editor, like Add File. Returns its path. |
| `create_folder` | `path` (required), `project` | Creates a folder, like Add Folder. Returns its path. |
| `rename` | `path`, `new_name` (both required), `project` | Renames a file or folder in place; open editors and breakpoints follow. Returns the new path. |
| `move` | `path`, `to_folder` (both required), `project` | Moves a file or folder into another folder, like dragging it in the Solution Explorer. Returns the new path. |
| `copy_file` | `path`, `to_folder` (both required), `project` | Copies a file into a folder, like Copy and Paste; a name in use becomes `Name - Copy.ext`. Returns the new path. |
| `delete` | `path` (required), `project` | Deletes a file or folder permanently, without asking; its editors close, unsaved changes included. |
| `go_to_definition` | `path`, `line`, `column` (all required, 1-based; the column in characters), `project`, `timeout_seconds` (default 120) | Where the symbol there is defined, from the project's language server (Roslyn for C#, TypeScript's for TypeScript and JavaScript, gopls for Go, rust-analyzer for Rust): each definition's path, line, column and line text. Framework symbols point to decompiled source in a temporary file. Unsaved editor changes count. The first call starts the server and waits for the project to load. |
| `go_to_implementation` | `path`, `line`, `column` (all required, 1-based; the column in characters), `project`, `timeout_seconds` (default 120) | What implements the symbol there (the types that implement an interface or derive from a class, the members that implement or override a member), from the same language server as `go_to_definition`: `count`, then each implementation's path, line, column and line text. Unsaved editor changes count. The first call starts the server and waits for the project to load. |
| `find_references` | `path`, `line`, `column` (all required, 1-based; the column in characters), `project`, `timeout_seconds` (default 120) | Where the symbol there is used, its declaration aside, from the same language server as `go_to_definition`: `count`, then each reference's path, line, column and line text. Unsaved editor changes count. The first call starts the server and waits for the project to load. |
| `get_file_outline` | `path` (required), `max_depth` (default all levels), `project`, `timeout_seconds` (default 120) | The symbols the file declares, from the project's language server, nested in `children`: each one's `name`, `kind` (`class`, `method`, `field`...), 1-based `line` and `column` of its name, `end_line` of its whole declaration, and `detail` (a signature or type) when the server gives one. Read only the lines of the member you need with `read_file`. Unsaved editor changes count. The first call starts the server and waits for the project to load. |
| `get_hover` | `path`, `line`, `column` (all required, 1-based; the column in characters), `project`, `timeout_seconds` (default 120) | What the symbol there is, as the editor's hover shows it: `contents`, its signature or type and documentation as text, or null where there is no symbol. |
| `search_symbols` | `query` (required), `max_results` (default 50), `project`, `timeout_seconds` (default 120) | The project's symbols whose name matches, as the language server matches it (usually fuzzy; rust-analyzer finds only types unless the query ends with `#`): each one's `name`, `kind`, `container`, `path`, 1-based `line` and `column` (null when the server gives only the file). Returns `total` and `truncated`. Finds declarations, where `search_files` finds text. |
| `get_symbol` | `path`, `symbol` (required; `Type.Member`, `Module::item`, parameters may be left out), `line` (picks one of several, such as overloads), `project`, `timeout_seconds` (default 120) | The whole lines of one declaration found by its name, body included, as the language server places it in the file now: `path`, `name`, `kind`, `start_line`, `end_line`, `text`. |
| `edit_symbol` | `path`, `symbol` (required), `line`, `action` (`replace`, `insert_before`, `insert_after` or `delete`; default `replace`), `new_text` (whole lines with their indentation; required unless `delete`), `save` (default true), `project`, `timeout_seconds` (default 120) | Changes the lines of the declaration `get_symbol` returns, through the editor, without an `old_text` to match. Returns the `start_line` and `end_line` of the new text. |
| `rename_symbol` | `path`, `line`, `column` (all required, 1-based; the column in characters), `new_name` (required), `save` (default true), `project`, `timeout_seconds` (default 120) | Renames the symbol there wherever it is declared and used, in every file, as the language server works it out (`textDocument/rename`): the `files` changed with their number of `edits`. Changes that create, rename or delete files are refused. |
| `get_code_actions` | `path`, `line`, `column` (all required), `end_line`, `end_column` (a range, for refactorings such as extracting a method; default the place), `project`, `timeout_seconds` (default 120) | The quick fixes and refactorings the language server offers there, as Ctrl+. lists them: each one's `title`, `kind`, `preferred` and the problems it `fixes`. The server is first asked for the file's problems, which its quick fixes need. |
| `apply_code_action` | `path`, `line`, `column`, `end_line`, `end_column` (as given to `get_code_actions`), `title` (required, exactly as listed), `save` (default true), `project`, `timeout_seconds` (default 120) | Applies that code action: the server works out its changes (`codeAction/resolve` when it fills them in only then), which go through the editor in every file they touch. An action that only runs a command of the server is refused. |
| `get_diagnostics` | `path` (a file, or a folder; default the whole project), `severity` (`problems`, `all`, `error`, `warning`, `information` or `hint`; default `problems`: errors and warnings), `max_diagnostics` (default 100), `project`, `timeout_seconds` (default 120) | The errors and warnings the project's language server finds in the code as it is now, without a build: what a change broke, a second or so after it. See [Live diagnostics](#live-diagnostics). The first call starts the server and waits for the project to load. |
| `read_file` | `path` (required), `start_line` (default 1), `line_count` (default 2000), `image`, `binary` (both default false), `project` | Returns `total_lines`, the requested lines from the editor, `final_newline` and `unsaved`. Use `binary=true` for the file's original bytes on disk as `bytes_base64`, or `image=true` for a raster image as `image_base64`. Both byte transfers accept files up to 16 MiB. Line options apply only to text. Reading opens no tab. |
| `edit_file` | `path`, `old_text`, `new_text` (all required), `replace_all` (default false), `save` (default true), `project` | Replaces exact text, as typing it in the editor does; `old_text` must occur once unless `replace_all`. An open file changes in its tab, live in every window; one not open changes on disk, or with `save: false` in a tab opened to hold the unsaved change. Line endings and encoding are kept. Returns `replacements`. |
| `write_file` | `path`, `text` (both required), `save` (default true), `project` | Gives a file all of its text, like `edit_file`; a file that does not exist is created as Add File does (its folder must exist). Returns `created`. |
| `save_file` | `path` (required), `overwrite` (default false), `project` | Ctrl+S on an open file. When something else wrote the file since the editor read it, nothing is saved and the error starts with `changed_on_disk`: read the file, then `reload_file` to take the disk's text, or `save_file` again with `overwrite: true` to replace it. |
| `save_all` | `project` | Saves every open file with unsaved changes. Returns `saved`, `unsaved_left`, and `not_saved`: each file not saved with its `path` and `reason` (`changed_on_disk`, or why writing failed). |
| `close_file` | `path` (required), `discard` (default false), `project` | Closes the file's tab; with unsaved changes only when `discard` (they are lost). |
| `reload_file` | `path` (required), `project` | Reads an open file again from disk into its tab, throwing its unsaved changes away. |
| `move_file_tab` | `path`, `to` (both required: a zero-based tab index), `project` | Moves the open file's tab there, as dragging it does; the same tab stays active and the project remembers the order. Returns `open_files` in their new order. |
| `set_file_view` | `path`, `view` (both required; `view` is `source` or `preview`), `project` | Shows an open Markdown or SVG file's tab as its source in the editor or rendered (an SVG as its picture), as the Source / Preview switch above it does. Such a file opens rendered, and each tab keeps its view while it is open. Returns `path` and `view`. |
| `search_files` | `query` (required), `match_case`, `whole_word`, `regex` (all default false), `max_matches` (default 200), `project` | The Search panel: the matching lines of the project's files (those the explorer lists), each with 1-based `line`, `column` and `text`. Reads the saved files. Returns `total_matches` and `truncated`. |
| `list_files` | `path` or `row` (the row to start from, by its path or its id; a solution's folders and projects have only an id), `depth` (default 3), `project` | The explorer's tree: each row's `row` id, `label`, `kind` (`root`, `group`, `project`, `folder`, `file`), `path` and the `actions` of its context menu; rows below `depth` give `children_count`. |
| `run_explorer_action` | `row`, `action` (both required: an id and an action label from `list_files`), `project` | Does what that context menu entry does: build one project of a solution, Set as Startup Project, open its file. A build runs on; follow it with `get_status` and `get_build_errors`. |
| `get_git_changes` | `path` (absolute path from a previous listing, limits the result to that file and its diff to 2000 lines and 512 KiB, with `diff_truncated: true` if shortened), `context_lines` (0–65535 unchanged lines on each side, defaults to Git’s setting), `diff` (default false), `include_revert_versions` (default false), `count_only` (default false), `comparison` (`{ "Branch": name }`: the working tree with where the checkout left that local branch; `{ "Turn": { "before", "after" } }`: two commits, such as the checkpoints around a chat's turn), `range` (with `path`, that file alone in the `range` a comparison gave it, or `{ "Turns": [[before, after], …] }` for a diff of each pair), `project` | The Source Control panel: `repository` and each change's `path`, `relative_path`, a rename's `original_relative_path`, `kind` (`modified`, `added`, `deleted`, `renamed`, `untracked`, `conflicted`), with `diff` its diff against HEAD, and with `include_revert_versions` its `revert_version` (or `revert_unavailable`, why it has none): HEAD's commit and what the index and the disk hold of its files. With `count_only`, `changed_files` (how many) in place of the changes. With `comparison` or `range`, the files that differ in it, each with its `range`, never with a `revert_version`, and `compared: true`. `repository: null` outside git. |
| `revert_git_changes` | either `paths` (absolute, or relative to the repository) or `reviewed_changes` (each `relative_path` and `revert_version` from `get_git_changes`), `project` | Undoes those files' changes, as **Revert** in the Changes panel's context menu does: each goes back to what HEAD has, staged and unstaged alike; a file HEAD doesn't have (added, untracked, a rename's new name) is deleted, and a rename's original comes back. Nothing is reverted when a `reviewed_changes` entry changed since its version was given, a file is named twice, or a rename's original holds a file again. Returns the changes left, as `get_git_changes` (with versions for `reviewed_changes`). |
| `list_branches` | `project` | The `current` branch, the local `branches` and the `worktrees` of the project's repository. |
| `switch_branch` | `branch` (required), `project` | `git switch`, as the branch menu does; open files reload. An agent can switch the checkout its own thread works in, while it works. Rejected while another agent works there or files have unsaved changes, or with git's message. Returns the `branch` now checked out. |
| `close_project` | `project`, `discard` (default false) | Takes the project out of the list, as Remove Project on its row does: its terminals and apps end, with the workspaces its threads work in. With unsaved changes, in the project or in its threads' workspaces, only when `discard`; the error lists the unsaved files. A remote project closes on its machine, which checks what is unsaved there, and leaves the list once it has; with `discard` its machine discards only what it found unsaved when asked (a machine whose code-code is too old to be asked refuses). Returns the projects left. |
| `move_project` | `to` (required: a zero-based index in the list), `project` | Moves the project to that place in code-code's list, as dragging its row in the Projects panel does; the shown project stays shown. Remembered. Returns the projects in their new order. |
| `wait_for_events` | `project`, `events` (names to wait for; default all but the `thread_` ones), `since` (a seq), `timeout_seconds` (default 60) | Waits until something happens in the project, instead of polling, and returns `events` (each with `seq`, `event`, `project` and its details), `next` (pass it as `since` next time), `missed_some` and `closed`. A thread's agent hears only what happens in the workspace its thread works in; `closed` is true, and the wait ends, once that workspace is closed. See [Events](#events). |
| `get_editor_context` | `project` | What the user has in front of them: `active_file` with the caret (`line`, `column`) and `selection` (`start`, `end`, `text`), `unsaved_files`, `branch`, `status`, `run` (state and last build counts), `debugger` (state, and where it `paused`), and `next_event`, the seq to wait from. |
| `get_agent_instructions` | none | The user's suggestions for agents, as the handshake's instructions end with them: `path` (the file) and `text`. For clients that do not show server instructions. |
| `open_agent_instructions` | none | Shows the suggestions file in an editor tab of the project shown, as **MCP: Open Agent Instructions** does, writing the default suggestions first when there is no file. Returns `opened`, its path. |
| `get_project_memory` | `project` | The notes the project's agents keep for each other: `path` (the file) and `notes` (`title`, `text`). See [Project memory](#project-memory). |
| `save_project_memory` | `title` (required), `text` (required), `project` | Keeps a note there, in place of the one with the same title. Returns `path`, `title` and `created`. |
| `delete_project_memory` | `title` (required), `project` | Forgets a note. Returns `path` and `deleted`. |
| `open_project_memory` | `project` | Shows the file in an editor tab, as **MCP: Open Project Memory** does, writing it first when there is none. Returns `opened`, its path. |
| `get_phone_notifications` | none | Whether and where this machine tells the user's phone that an agent waits: `enabled`, `address`, `has_token` and `path` (the settings file, written first when there is none). See [Phone notifications](#phone-notifications). |
| `set_phone_notifications` | `enabled`, `address` | Turns that on or off, or moves it to another ntfy topic. Turned on, it sends a first message, and changes nothing when the server does not take it. Returns what `get_phone_notifications` does. |
| `list_chat_threads` | `project` | The project's chat threads with coding agents, as its Chat panel shows them (those it started in other folders too), the one that changed last first: `thread_id`, `title`, `harness` (the agent), `status`, `updated_at_ms`, `changed_files` (how many files are changed where the thread works, untracked ones too; left out outside Git) `aside_of` (the thread whose side questions it is for, else null), `waiting_on` (the background work its agent goes on after by itself) and `waits_for_threads` (the titles of the threads it is woken for), both empty when it waits for nothing, and `active` (one of the threads the user works with, a dot by the panel's **Threads** button until closed: `close_chat_thread`). See [Chat](#chat). |
| `send_chat_message` | `text` (required), `thread`, `aside` (default false), `new_thread` (default false), `agent` (default `claude`), `folder`, `model`, `effort`, `permission_mode`, `attachments`, `steer` (default false), `wake_when_done` (default true), `project` | Sends a coding agent a message, as typing it in the Chat panel does; queued while the agent works on an earlier one, or with `steer` taken into the running turn. `attachments` are files on the project's machine (pictures as images, up to 20 MB each; other files by their path, of any size). `model`, `effort` and `permission_mode` set the thread first. It goes to `thread`, else the thread that changed last, else (or with `new_thread`) a new thread of `agent` (`claude`, `codex`, `opencode`, `antigravity`, `kiro`) in the project's folder, or with `folder` (and `new_thread`) in that folder of the project's machine: the chat lists such a thread with its own, as when the user clicks the folder over a new thread in the Chat panel and picks another. With `aside` it is a side question about `thread`, as `/btw` in the panel: it goes to the one side thread under it, made the first time as a fork that knows its conversation, whose `thread_id` is returned. Returns `thread_id`. |
| `get_chat_thread` | `thread`, `transcript` (`none`, `summary` or `full`; default `none`), `wait` (default false), `timeout_seconds` (default 600), `project` | How a thread stands: `status` (`idle`, `running`, `waiting_for_approval`, `error`...), `agent`, `model`, `turns`, `last_turn` (model, effort, timing, tokens, context) and `latest_reply`, `open_requests` (approvals and questions it waits on), `background_tasks` (what its agent left running: `task_id`, `title`, `subagent`, `can_stop`, `running_s`) and `queued` (messages waiting; not those still on the device they were written on, which the machine has not got yet), `result` (what its agent reported of the last turn), `spawned_by`, `spawned` (the threads its agent started, and with `aside` true the one for the user's side questions, with those under them), `waits_for_spawned`, `waiting_on` (the background work it goes on after by itself) and `waits_for_threads` (the titles of the threads whose work it is woken for); with `transcript`, what was said (`full` adds the tools the agent used). With `wait`, first waits until the agent stops working. The thread that changed last when `thread` is not given. |
| `report_result` | `outcome` (required: `done`, `partial`, `blocked`, `failed`), `summary` (required), `commits`, `checks` (`name`, `passed`, `detail`), `open` | What came of the task the calling agent was given, said at the end of its turn: `get_chat_thread` gives it as `result`, and the agent that sent the work is told it. Only for the agent of a chat's thread. |
| `stop_background_task` | `task_id` (required), `thread`, `project` | Stops one thing the thread's agent left running in the background, a `task_id` of `get_chat_thread`'s `background_tasks` with `can_stop`; the agent and its other tasks go on. |
| `stop_chat` | `thread`, `project` | Stops what the thread's agent is doing, as the Chat panel's stop button does, and what the threads its agent started are doing. A message that waits for the conversation to be compacted first doesn't go to the agent, while the button sends it. |
| `close_chat_thread` | `thread` (required), `stop` (default false), `project` | Closes a thread with everything it started, as its × in the menu of active threads does: its agent ends, with what it left running in the background, and so does the workspace of its own it works in (a worktree's), with its apps, terminals and language server, unless another open thread works there. The open threads under it, those its agent started and the one for the user's side questions, close with it, and so do those under them. Its conversation and its files stay; opening it or sending it a message starts it again. While something of any of them still runs, or a file of their own workspaces is unsaved, all stay open: `closed` is false and `running` says what. Call again with `stop` once the user agreed to end that. What runs in the project's original checkout stays, being shared. A thread idle for a day closes by itself. Returns `thread_id`, `closed` and `running`. |
| `set_chat_thread` | `thread`, `agent`, `model`, `effort`, `permission_mode`, `title`, `resume_at_reset`, `workspace`, `worktree_path`, `branch`, `project` | Renames a thread, open or closed, with `title`, or changes what it runs with, as the Chat panel's pickers do: its agent (switched between turns), model, reasoning effort, permission mode (`read-only`, `ask-all`, `accept-edits`, `auto`, `full-access`), title, and whether it carries on when its agent's usage limit resets; and where a thread the user started with **+** in a Git project works until its first message (`workspace`: `local` or `worktree`, made at once, or with `worktree_path` a worktree of the repository made before, as `list_worktrees` gives it, on the branch it has), and, while it does not work, the branch it works on (`branch`: its folder switches to it as `git switch` does, forcing nothing; a worktree not made yet is made on it), as the menu in the thread's top row sets them. What is not given stays; `default` goes back to the default. `send_chat_message` takes `model`, `effort` and `permission_mode` too. |
| `list_chat_models` | `agent` (default `claude`), `project` | The models an agent offers on the project's machine, with the reasoning efforts each accepts, as the model picker lists them. |
| `answer_chat_request` | `request_id` (required), `decision` (required: `allow_once`, `allow_session`, `deny`, `deny_and_stop`), `answers`, `message`, `thread`, `project` | Answers an approval, a question or a plan the agent waits on (`get_chat_thread` `open_requests`), as the Chat panel's cards do. Agents are told to allow only what the user asked for or would clearly agree to. |
| `manage_chat_queue` | `action` (required: `remove`, `move`, `send_now`), `id` (required), `to`, `thread`, `project` | Changes the messages waiting in a thread's queue (`get_chat_thread` `queued`), as the panel's queue does. |
| `retry_chat_turn` | `turn`, `thread`, `project` | Sends what was asked in a turn again as a new turn, the last by default, as Retry on a failed turn does. |
| `get_chat_agent_info` | `kind` (`context`, `usage`, `status`, `session`; default `context`), `thread`, `project` | The agent's own report: what fills its context window, its plan limits and cost, its status, or the model and reasoning effort it runs with now (`session`), also when the thread leaves them to it. |
| `reset_chat_agent_limits` | `agent`, `reset`, `project` | Uses one of the early limit resets the account has with an agent (Codex), so its plan's limits start again now. It cannot be taken back: only when the user asks. |
| `list_project_forms` | none | The kinds of project added from a form rather than opened from files (`sql`: a PostgreSQL or Microsoft SQL Server server), with each form's fields: `id`, `label`, `kind` (`text`, `number`, `password`, `choice`, `checkbox`), `default`, `required`, `choices`, `shown_when` and `advanced` (behind the dialog's Advanced button; an agent may fill it like any other). |
| `test_project_form` | `kind` (required), `values` (required: each field's value by its id) | Tries the values without adding the project: for a SQL server, connects and counts its databases. Fails with why it could not. |
| `create_project` | `kind` (required), `values` (required) | Adds the project the form describes and shows it, as **Add SQL Server...** in the Projects panel's **+** menu does. A SQL server's settings are kept in code-code's configuration folder, its password apart and readable only by the user. Returns its `path`, for `project`. |
| `edit_project` | `values` (required), `project` | Changes a project made from a form, as **Edit...** on its row in the Projects panel does: only the `values` given change (its `name`, `connection_string`, `password`...), and its connection string wins over `host`, `port`, `user` and `database`. The project opens again with them, in its chat threads' own sessions too, its tabs closed. |
| `get_tree` | `item`, `timeout_seconds` (default 30), `project` | The tree a project shows in place of files (a SQL server's databases; their tables, views, procedures and functions; a table's columns, keys and indexes): the children of `item`, or the top items, read from the server the first time. Each has an `id` to pass back, `label`, `detail`, `kind`, `icon` (the shape it is drawn as), `expandable` and the `actions` `run_tree_action` takes. |
| `refresh_tree` | `item`, `timeout_seconds` (default 30), `project` | Reads the children of `item` (the whole tree when omitted) from the server again, and returns them. |
| `run_tree_action` | `item` (required), `action` (required: its id or label), `timeout_seconds` (default 120), `project` | Does an action of a tree item, as its context menu does, and waits until it is done: `select_top`, `edit_top`, `design`, `new_query`, `modify`, the `script_*` actions and `refresh`. Returns the views it `opened`, the document it `shows`, opened by it or already open (`id`, `document`: its title, `kind`: `query` or `view`, and how many `results` a query's run left), and its `error`. |
| `open_query` | `text`, `context`, `project` | Opens a new query tab (never saved) in `context` (a database; the server's default when omitted). Returns its `document` title and its `id`; the tools take either, and the id tells it from another document of the same title. |
| `run_query` | `text`, `document`, `context`, `title`, `max_rows` (default 100), `timeout_seconds` (default 300), `project` | Runs `text` in `context`, or an open query `document` (all of it, or only `text`, like Execute on a selection), and waits for its `results`: a grid per result set (`columns`, the first `max_rows` `rows`, `null` for NULL) and the messages, also shown under the query's text. `text` without `document` opens a new query tab, titled `title`, for it. PostgreSQL runs statement by statement, SQL Server batch by batch (`GO` lines); the run stops at the first error. |
| `cancel_query` | `project` | Asks the server to stop the query that runs. |
| `list_query_contexts` / `set_query_context` | `document` and `context` (required, to set), `project` | The databases queries run in and the open queries with each one's and its `id` / choose the database a query runs in. |
| `get_query` | `document` (required), `project` | An open query: its `text`, its `context`, whether it is `running`, the `results` its last run left (read with `get_view`) and the `error` of the project's last run or action. Says when a run `run_query` did not wait for has ended. |
| `set_query_text` | `document` and `text` (required), `project` | Replaces the whole text of an open query, as typing in its tab does. |
| `close_query` | `document` (required), `project` | Closes an open query; its text and its results are lost, as a query is never saved. |
| `get_query_completions` | `document` (required), `offset` (bytes; default the end), `limit` (default 100), `project` | What the query's autocomplete offers there: keywords, tables, views, functions, and the columns of the tables the query names (after `alias.`, that table's columns only). |
| `list_views` | `project` | The grids and texts open: in the editor (a table's rows to edit, its design) and under a query that ran (its results and messages), each with its `view` name, the `document` it shows in and its `document_id`, `editable` and `changed_rows`; the `documents` open, those of queries that did not run too, each with its `id`, title (`document`), `kind` (`query` or `view`), `context` and whether it is the `active` one; and the `active_document` the editor shows. A document's `id` (`doc:3`) names it to the other tools as its title does, and its view too. |
| `get_view` | `view` (required), `offset` (default 0), `limit` (default 100), `project` | A view's `columns` (name, type, numeric, key, editable) and `rows` (index, `state`: unchanged, changed, added or deleted, `cells`, and for a changed or deleted row its `original` ones), or its text. |
| `edit_view` | `view` (required), `edits` (required), `project` | Edits an editable grid (Edit Top 200 Rows, Design), as typing in its cells does: `{"set": {"row", "column", "value"}}` (`value` null for NULL), `{"add_row": {column: value}}`, `{"delete_rows": [rows]}`, `{"revert": true}`. Nothing reaches the database until `apply_view_changes`. |
| `get_view_changes` | `view` (required), `project` | The statements that would apply the grid's changes: UPDATE, INSERT and DELETE by primary key for rows, ALTER TABLE for a design. |
| `apply_view_changes` | `view` (required), `timeout_seconds` (default 120), `project` | Applies the changes in one transaction, all or none (each row edit must change exactly one row), then reads the view again. Fails with the server's error when nothing was applied. |
| `refresh_view` / `close_view` | `view` (required), `project` | Reads an editor view from the database again / closes a view's tab, or the results under a query (all of them, for one of its results); changes not applied are lost. |
| `export_view` | `view` (required), `format` (required: `csv`, `json` or `text`), `path`, `save_on` (`local` or `project`; default `local`), `project` | Writes a grid as CSV, as JSON (an object per row) or as text in columns underlined with dashes (Results to Text), to `path`, or returns the text without one. `path` is on this machine (a remote project's rows come from its copy here), or with `save_on` `project` on the machine the project runs on. |
| `select_view` | `view` (required), `project` | Shows a view: its editor tab, or a result under the query that ran. |
| `publish_artifact` | `title` (required), `html` or `path` (an `.html` file), `thread`, `machine` | Shows the user a web page the agent made (a diagram, a chart, a report): the chat shows it as a card that opens it in the system's browser. Publishing the same title again makes a new version of the same artifact, which the open page loads by itself, keeping its scroll. See [Artifacts](#artifacts). Returns its `thread`, `name`, `version` and `url`. |
| `list_artifacts` | `thread`, `machine` | A thread's artifacts (every thread's without one), newest first: `thread`, `name`, `title`, `version`, `updated_at_ms` and `url`. |
| `get_artifact` | `thread` (required), `name` (required), `version`, `content` (default true), `machine` | An artifact as `list_artifacts` gives it, with the page of its newest version (or of `version`) as `html`. |

### UI tools

Some tools only change what the user sees: which tab or panel shows, the order of tabs, a
highlight. They help a person follow what an agent does, and the work itself never needs them;
the other tools read and do everything. `tools/list` marks them: their description starts with
`UI tool: ` and their `_meta` is `{"code-code/category": "ui"}`, and the server's instructions tell
agents to use them only to show the user something.

What a project shows is the engine's, so every window of the project follows it, on any machine:
`open_file`, `navigate_back` / `navigate_forward`, `reveal_in_explorer`, `select_terminal`,
`move_terminal`, `select_terminal_text`, `set_bottom_panel_visibility`, `move_file_tab`, `set_file_view`,
`open_test`, `open_test_output`, `move_project`, `open_agent_instructions`, `open_project_memory` and `select_view`.

How a window lays itself out is the window's own. These tools act on the window of this machine,
the desktop or the terminal UI, that the user used last, whatever project a call names, and fail
while none is open (`open_in_browser` needs the desktop):

| Tool | Arguments | Result |
| --- | --- | --- |
| `set_lead_panel_visibility` | `visible` (required) | Shows or hides the Lead panel, as **View: Toggle Lead** does; its agents go on. Remembered. Returns `visible`. |
| `set_projects_panel_visibility` | `visible` (required) | Shows or hides the Projects panel, as **View: Toggle Projects** does. Remembered. Returns `visible`. |
| `set_right_panel_visibility` | `visible` (required) | Shows or hides the right panel (Solution Explorer, Search, Changes, Tests), as the toggle at the end of the status bar does. Remembered. Returns `visible`. |
| `set_editor_area_visibility` | `visible` (required) | Shows or hides the editor area (the open files and the terminal panel), as the toggle at the right end of the status bar does; while it is hidden, the left column takes its width, and opening a file shows it again, and closing that file's tab (the last tab) hides it again; shown by this tool, it stays when its tabs close. Remembered. Returns `visible`. |
| `select_right_panel_tab` | `tab` (required: `explorer`, `search`, `changes` or `tests`) | Shows that tab of the right panel, and the panel, as clicking the tab does; Changes only in a git repository, Tests only for a project with test runs or a usual command for them. Remembered. Returns `tab`. |
| `set_changes_layout` | `layout` (required: `tree` or `list`) | Lays out the changed files in the Changes panel as a tree of their folders or as a list, as the panel's List / Tree switcher does. Remembered. Returns `layout`. |
| `set_projects_view` | `search`, `expand`, `collapse` | What the Projects panel shows, as its search box and machine rows do. The panel is a tree rooted at the machine whose Lead the Lead panel shows (`show_lead` picks it): its projects, then each machine it added, whose projects and machines show under it once expanded (`expand`, a host; expanding connects to it). A search shows the matching projects in every machine of the tree. What is not given stays; nothing is remembered. Returns the `search`, the machines `expanded` and the projects `shown`. |
| `show_lead` | `machine` (required: `this_machine` or a host of `list_machines`, `workpc/buildbox` included) | Shows that machine's Lead in the Lead panel, connecting to it and showing the panel when it is hidden, as the Lead button on a machine's bar in the Projects panel does; a Projects panel that follows the Lead shows its projects then, and when the project shown is neither on that machine nor on one reached through it, its first project shows. Remembered. Returns the `machine` whose Lead shows. |
| `disconnect_machine` | `host` (required, one of `list_machines`, `workpc/buildbox` included) | Ends the window's connection to that machine and to those reached through it, as **Disconnect** on its row does: it stays in the list, collapsed, and what runs there goes on. The window connects to it again only once it is expanded, its Lead shown or one of its projects is. |
| `show_chat` | `project` (required: a project, or `null` to hide), `thread` | Shows the project, with its chat in the Chat panel, right of the Projects panel: its list of threads, or the `thread` given (a `thread_id` of `send_chat_message` or `list_chat_threads`); or hides the panel. Remembered. The workspace the thread works in opens afterwards: the call does not wait for it, and the window says so if it cannot open. Returns the `project` whose chat shows, or `null`, and the thread it is `opening`. |
| `open_in_browser` | `path` (required: an `.html` or `.htm` file), `project` | Shows the page in the default browser of the computer the window runs on, as the **Open in Browser** button above an HTML file's tab does. A page of this computer opens from where it is, with the files it links to; a remote project's page must be open in the editor, and a copy of its text opens from a temporary folder here. Without `project`, the project on this computer holding the file, else the one shown. Returns `path`. |

### Chat

A project's chat is a conversation with a coding agent (Claude Code, Codex, or an ACP agent)
working in the project's folder. The agents run in agent-chat's host (`agent-chat-host`, from
agent-chat, taken from [Agentloft](https://github.com/agentloft/agentloft)) on the machine the
project is on, which keeps its threads in `~/.agent-chat`; the Chat panel and these tools are
its clients, so a thread goes on when nobody watches it, and the panel and an agent see the
same threads. A call for a project of another machine runs there, like every project tool.

```json
{ "name": "send_chat_message", "arguments": { "project": "Api", "text": "Add a health check endpoint" } }
{ "name": "get_chat_thread", "arguments": { "project": "Api", "wait": true, "transcript": "summary" } }
```

An approval or a question the agent waits for (`status: "waiting_for_approval"`) is answered
by the person in the Chat panel, or by an agent they gave that authority to (`answer_chat_request`).

#### Testing

`run_tests` is for agents and people alike: one run at a time goes on a machine, whoever asks, the
others wait for their turn. When the agent of a chat's thread calls it, `wakes_you` is true: it ends
its turn, and a message in its thread wakes it with the report. Any other caller, one on
another machine too, waits with `get_test_run` and `wait: true`. The user sees every run in the **Tests** tab
of the right panel; those they start there wake nobody.

Stopping or closing the thread that asked stops its runs. An agent
whose run ended because code-code did is told so when code-code starts again. The tests
themselves are read from the output of the commands below; of any other command, only how it
ended and what it printed.

| Project | Default command | Read and run again by name |
| --- | --- | --- |
| Rust | `cargo test --workspace --no-fail-fast` | `cargo test` |
| .NET | `dotnet test` on the solution, in the chosen configuration | `dotnet test` with `--logger "console;verbosity=normal"`; with Microsoft.Testing.Platform (`global.json`), `--output Detailed`, which cannot run only some tests again |
| Go | `go test -json ./...` | `go test` with `-json` |
| Node.js | the package's `test` script, after installing missing dependencies | a script that starts Jest, Vitest, Mocha or `node --test` |

`find_tests` asks the project's kind for its tests, whatever command runs them. For Rust, .NET and Go it builds
them, so it waits for its turn among the runs. For Node.js it only installs the dependencies, when they are
missing. Jest and `node --test` name only the test files, and Go no subtests: those are known once they run. The tests
of a file stay in the list from then on.

##### Test machines

A test machine is a code-code that runs the tests of the machines that reach it. `set_test_machine` (`on`,
required) makes this machine one, or the one given as `machine`; `list_machines` says which are
(`test_machine`). `run_tests` with `on` has a project's tests
run there, that time and from then on; `choose_test_machine` only from the next run on. `on` names the machine as the project's own machine reaches it: for a project on
`workpc`, its `buildbox` is `buildbox`, not `workpc/buildbox`.

- The machine gets the files as they are when the run is asked for, what is not committed too, without what Git
  ignores. Only what it lacks is sent (`state` `sending`, with `sent_percent`).
- It runs the command in its own queue, in a copy it keeps for the next run. It lists the copy among
  its projects, with `tests_of`. `delete_test_copy` deletes the copy, and so does closing that project there.
- One that cannot be reached ends the run as `not_started`. It does not run elsewhere. `on` refuses one that is not
  added, or that says it is no test machine.
- Once the machine a project's tests run on is removed, or is a test machine no longer, they run on the project's own
  machine (`here`). One that is only not connected stays chosen.
- When the connection is lost meanwhile the run ends as `interrupted`, and stops there.
- `find_tests` looks for the tests on the project's own machine.

#### Working together

An agent of a chat's thread that sends work to another thread, on any machine, ends its turn: a
message in its own thread wakes it when that agent ended its turn, failed, was stopped or needs an
answer. The message starts with `[code-code, not the user]`, and has the thread's `report_result`,
else its last reply, or the open requests with their ids. `wakes_you` in the answer of
`send_chat_message` says it will come. It does not when the call says `wake_when_done: false`, or
the message goes to the thread that started the sender's own.

- What the agent reads itself with `get_chat_thread` it is not told again.
- A thread whose agent rests while a thread it started still works is not finished: its
  sender is told once it is. Of a thread on another machine, only its own turn counts.
- An agent whose thread the user stopped, closed or archived is not woken.
- What is followed is remembered when code-code restarts.

A thread an agent starts is under its own: `get_chat_thread` lists it in `spawned`, the chat shows
it as a card with its live status that opens it, and stopping the agent stops it, on other machines
too. A thread on another machine is not in `spawned`, since that machine's host keeps it.

A project's new thread works where `workspace` says, among what `list_thread_workspaces` lists
for the project. For a Git project that is `local` (the project's checkout, on its branch with
its changes on disk, shared with the user and the other local threads) unless the call asks for
`worktree`: a Git worktree of the thread's own, on a branch `code-code/<name>` made from the
commit the project's checkout is at when the call is made, without its uncommitted changes. The
worktree is made when the message is sent; when it cannot be, the error names the thread to send
it to again. Other plugins offer their own workspaces (a SQL server's thread gets a session of its
own), some with settings given as `workspace_options`, checked by the plugin on the project's
machine before the thread is made (a required one left out is refused). The answer, `list_chat_threads` and
`get_chat_thread` say where each thread works (`workspace`). A follow-up keeps its thread where
it is. The user's **+** in the Chat panel starts a thread in `local` too, which the user can move
to a worktree before its first message.

```json
{ "name": "send_chat_message", "arguments": { "project": "Shop", "new_thread": true, "workspace": "worktree", "text": "Implement the search filter." } }
```

#### Project memory

Each project has notes its agents share, in whichever thread, worktree or harness they work:
decisions and why, constraints, traps that the code, its history and its docs do not say. They are
a Markdown file per project on the project's machine, in `project-memory` of code-code's config
folder: each `## title` starts a note. An agent is given the titles, with the start of each note, at
the handshake (the newest 40), and reads the rest with `get_project_memory`. The user reads and
edits the file with ☰ > File > Open Project Memory (**MCP: Open Project Memory** in the palette).
It is not part of the repository.

#### Phone notifications

A machine can tell the user's phone that an agent waits for them while code-code is not open there.
When a thread of one of its chats has waited 30 seconds for an approval or an answer, it posts a
message to a topic of an [ntfy](https://ntfy.sh) server, ntfy.sh or the user's own, which the ntfy
app on the phone shows. The message says that an agent waits, and nothing of what it asks. Its link,
`codecode://thread/<id>`, opens the thread in code-code on the phone. It has
ntfy's default priority: a high one vibrates long. Android may hold it back for a while on ntfy.sh,
unless the topic has **Instant delivery** on in the ntfy app.

It is off until the user turns it on, on each machine: with `set_phone_notifications`, or in
`phone-notifications.json` of code-code's config folder (☰ > File > Phone Notifications): `enabled`,
`address` (the topic; the one it starts with cannot be guessed, and who knows it can read the
messages) and `token`, for a server that asks for one. On an Android phone, the inbox behind the bell
turns it on with a tap once the ntfy app is installed, and has the app listen to the address.

### Terminal examples

All operations are scoped to one project. Use `list_terminals` to find every open bottom-panel tab, including debugger output. Prefer the returned string `id`: it stays unchanged when another tab closes or the title changes. IDs expire when their tab closes or the app restarts. Numeric indexes refer only to the terminal list, so Debug's position at the start of the UI strip does not shift them. Ambiguous titles are rejected.

Open a shell without selecting it and keep the returned `id`:

```json
{"name":"open_terminal","arguments":{"project":"App","title":"Agent shell","cwd":"src","select":false}}
```

Submit a command, then read its output using that ID (replace `terminal:123` below with the actual returned value):

```json
{"name":"execute_terminal_command","arguments":{"project":"App","terminal":"terminal:123","command":"dotnet --info"}}
```

```json
{"name":"get_terminal_output","arguments":{"project":"App","terminal":"terminal:123","tail_lines":200}}
```

Commands run in the existing process, preserving a shell's working directory and environment. If the terminal is running an interactive program, it receives the submitted line instead. `submitted` means input was queued; it does not report command completion or a command exit code. The tab's `running` and `exit_code` describe its process, not the last command. `initial_cwd` is the starting directory, not a tracked current directory after `cd`.

Send Ctrl+C, or respond to an interactive prompt:

```json
{"name":"send_terminal_input","arguments":{"project":"App","terminal":"terminal:123","text":"\u0003"}}
```

```json
{"name":"send_terminal_input","arguments":{"project":"App","terminal":"terminal:123","text":"yes","press_enter":true}}
```

Use `accepts_input` to distinguish live PTYs from exited processes and debugger-output-only tabs. Those read-only tabs can still be listed and read. The `panel:debug` tab exposes `call_stack`, `locals` and `watch`; choose a section with `select_terminal` and read it with `get_terminal_output`. Its snapshot contains rows already cached by the UI; use `get_debug_state`, `get_watches` and other debugger tools for fresh queries and deeper values.

### Worktree examples

To keep both checkouts open, use `open_project` with the second checkout's solution/project file (or open its directory as a folder project). To replace the current project with its counterpart, use:

```json
{"name":"switch_worktree","arguments":{"project":"E:/repo/src/App.slnx","worktree":"E:/repo-feature"}}
```

Then pass the returned `path` as `project` to `open_file`, `build`, `start`, or other tools. Use file paths from the target checkout for file operations. Switching to the current checkout returns `changed: false`. A missing counterpart or a directory not listed as a worktree of the same repository returns an error and keeps the source project open.

### Plugin tools

Each project plugin can add its own tools. They are listed with the others, take a `project`
argument like them, and are rejected for a project of another kind. The .NET plugin adds
`create_startup_configuration`.

### Other machines

`list_machines` lists the machines added, then those they added as far as they are known
(reached through them: `host` `workpc/buildbox`, `added_by` `workpc`): each one's `host`, the `computer` it said it is
(`user@hostname`, once connected), its `connection` (`idle`, `connecting`, `online`, or
`offline` with `offline_reason`), how busy it is (`load`: `cpu_percent`, and `used_bytes` and
`total_bytes` of its `memory` and of the `disk` its home folder is on, measured in the last 30 seconds; null while it is not online, or
when its code-code is too old to say), whether it is expanded in the Projects panel (`expanded`), whether
the Lead panel shows its Lead (`lead_shown`), how many of its projects are listed, and the
project files its plugins open (`opens`: `kind` and menu `label`, once it said), and whether it is a
[test machine](#test-machines) (`test_machine`; null while it is not online, or when its code-code is too old to say; `test_machine_here` for this one). It gives
this machine's name too (`this_computer`), how busy it is (`load_here`, as `load`, measured for
the call; null when it can't be measured), and whether its Lead shows (`lead_shown_here`). `clients`
are the connections to this machine's code-code now, from other machines, phones and its own
windows: each one's `computer` (`user@hostname`, a phone's maker and model) and `identity` (what
tells it from other code-codes), both null from a code-code too old to say, whether it is a
`phone`, the computer it comes `through` when another machine passes it on, when it connected
(`since_ms`), and whether it is a `parent`: a machine or phone that added this one. `blocked`
are those kept out, with the same `computer`, `identity` and `since_ms`. `remove_machine` (`host`, required) takes a
machine, the machines it added and their projects out of the list; they go on
running there. One that another machine added (`workpc/buildbox`) is removed from that machine.
To only end the window's connection to a machine, `disconnect_machine`.

`remove_parent`, `block_parent` and `unblock_parent` (`parent`, required: its `computer` or
`identity`) are what the network's graph does to the parents of this machine. A removed parent
takes this machine out of its list, and may add it again; its code-code must be new enough to.
`block_parent` blocks its connection to this machine, also where it comes through another one,
until it is unblocked; its connections to other machines and its ssh access are not touched. Every tool that takes `machine` takes the path of one reached through another.

The remote plugin (D-16, D-18) adds tools that reach another machine's code-code over ssh, to the
code-code running there (when none runs, one is started without a window: that needs
`code-code` on the machine's `PATH`, or `program`). When the machine
asks for a password, the window used last asks the user; while none is open nobody can
answer, so the call fails. Each tool also takes `program`: where code-code is on that machine
when it is not on its `PATH` (`C:\Tools\code-code\code-code.exe`), remembered for the
machine. Without it, a machine where none runs and none is on its `PATH` fails with that hint. `host` is the machine as ssh names it: a host name, `user@host` or a `Host` of
`~/.ssh/config`.

| Tool | Arguments | Result |
| --- | --- | --- |
| `add_machine` | `host`, `program` | Adds the machine and shows it: its projects in the Projects panel, which follow the ones it has open from then on, and its Lead in the Lead panel. Returns its projects. |
| `edit_machine` | `host`, `new_host`, `program` | Reaches a machine added at `new_host` from now on, once its code-code answered there; it keeps its place in the list. One that another machine added (`workpc/buildbox`) is changed on that machine, where `new_host` is as its ssh names it. Returns its projects. |
| `list_remote_directory` | `host`, `path` (default: the home folder) | The folders, and the files that open as projects, in a folder of a machine added. |
| `create_remote_folder` | `host`, `path` (the folder to create it in, absolute, there), `name` | Creates a folder on a machine added, to open as a new project there. Returns its `path`. |
| `open_remote_project` | `host`, `path` (absolute, there) | Opens the project in that machine's code-code and shows it here. Returns its `path`. |

Once listed, every tool given that `path` as `project` (or acting on the remote project while it
is shown) runs on that machine: `build`, `start`, terminals, debugging and files. File paths
are that machine's: a file tool given only a `path` runs on the remote project whose folder holds
it (`C:\Users\me\Repo\src\App.cs` and `c:/users/me/repo/src/App.cs` alike for a Windows
machine). When projects of several machines (this one included) hold the path, the call fails
and names them: give `project` or `machine`. Only `list_projects`, `open_project`, `close_project`, `move_project`, the machine
tools and the [window's tools](#ui-tools) act on this code-code's own list and window;
`close_project` on a remote project closes it there first, and only if that machine has no
unsaved changes in it (or `discard` is set, which discards only what it found unsaved), since
the list follows that machine's. A thread's call that runs on another machine is refused there,
changing nothing, when the thread works elsewhere since the call was made.

### Artifacts

An artifact is a page a chat's agent publishes with `publish_artifact`; `thread` defaults to
the agent's own thread (the bridge's `--thread`). Its versions are kept in code-code's
configuration folder (`artifacts/<thread>/<name>/<version>.html`) on the machine the chat
runs on, and the MCP server serves them on its port: `/artifacts/<thread>/<name>` the newest
version, `/artifact-versions/<thread>/<name>` its version number, which the page polls each
second to reload when a newer one is published. Another machine's artifact is served here
through `get_artifact` with `machine`, at `/artifacts/@<machine>/<thread>/<name>`. The chat's
card and its header's menu open that URL in the system's browser.

The page is sandboxed by its Content-Security-Policy: it has an opaque origin, so its
requests to `/mcp` carry `Origin: null` and are refused; it reaches nothing but its versions,
and scripts, styles and fonts only from cdnjs, jsDelivr, unpkg, Tailwind's CDN, Plotly's,
jQuery's and Google Fonts. Pages are served only to requests whose `Host` is local.

### Events

code-code keeps a log of what happens in its projects, numbered by `seq`, so an agent can wait
for it instead of polling: start the app, then `wait_for_events` with `events: ["app_ready",
"app_exited"]`; set a breakpoint, ask the user to use the app, then wait for `debugger_paused`.

| Event | Details |
| --- | --- |
| `build_started` / `build_finished` | `terminal`; when finished, `result` (`succeeded`, `failed`, `stopped`), `errors`, `warnings` |
| `app_started` / `app_exited` | `terminal`, `app`; when exited, `exit_code` (`null` when killed) |
| `app_ready` | `url`: an app asks for its page to be opened |
| `debugger_paused` / `debugger_resumed` | `app`, `reason`, `file`, `line` |
| `terminal_closed` | `terminal`, `title`: a shell's tab closed (its program ended, or someone closed it) |
| `file_edited` / `file_saved` | `path`: a file got unsaved changes (in a window or by an agent) / was saved |
| `branch_switched` | `branch` |
| `diagnostics_changed` | `errors`, `warnings`: the language server finds another number of them in the code than before; `get_diagnostics` lists them |
| `thread_finished` | `thread_id`, `title`, `spawned_by`, `outcome` (what its agent reported, if it did), `stopped`: the agent of a thread of the project's chat ended its turn |
| `thread_failed` | `thread_id`, `title`, `spawned_by`, `error`: its turn failed |
| `thread_needs_answer` | `thread_id`, `title`, `spawned_by`, `requests`: it waits for these approvals or answers |
| `test_run_ended` | `run_id`, `command`, `state`, `passed`, `failed`, `ignored`: a test run ended; `get_test_run` has its report |
| `error` | `title`, `message`: something failed that the window shows the user (a file that cannot be saved, a branch git refuses, a remote project that cannot open) |

Without `since`, only what happens after the call counts. Passing each answer's `next` as the
following call's `since` misses nothing in between; the log keeps the last 1000 events
(`missed_some` says older ones were dropped). The log compares a project's state each time it
changes (after 150 ms of quiet), so a terminal that opens and ends within that is not seen.
A remote project's events come from its machine.

The `thread_` events come only to a wait that names them, and are logged from the first such wait
(or the first message an agent sends to another thread) on. A project's wait hears of the threads
of that project; one with `project: "@lead"` of every thread of the machine.

### Context for hooks

`code-code context [project]` prints `get_editor_context` of the running code-code as JSON.
Agents whose hooks run a command before each prompt can hand it to the model, so "this" and
"here" mean what the user has selected.

`code-code hook post-edit` is a Claude Code `PostToolUse` hook for the tools that write a
file: when the running code-code's language server finds errors in the file written, the
agent reads them with the tool's result (`additionalContext`), without a build or a
`get_diagnostics` call. It prints nothing when there are none, when code-code is not running,
or for a file no language server reads, and waits 20 seconds at most for the server. In
`~/.claude/settings.json` (or a project's `.claude/settings.json`):

```json
{
  "hooks": {
    "PostToolUse": [
      { "matcher": "Edit|MultiEdit|Write", "hooks": [{ "type": "command", "command": "code-code hook post-edit" }] }
    ]
  }
}
```

### Startup examples

`project` identifies the open solution in code-code. The `Startup` option identifies a runnable project within that solution or a named startup profile. Use `get_status` `run.options` for the choices; `run.details.project_details` includes runnable project paths, and `run.details.launch_profile_details` lists each profile's projects. Project file paths may be absolute or relative to the solution. Use a path when project names are ambiguous; an existing profile name takes precedence over a project name.

Start only the API in Release:

```json
{"name":"start","arguments":{"project":"App","options":{"Startup":"Api","Configuration":"Release"}}}
```

Create and select a profile that starts two projects, then run it:

```json
{"name":"create_startup_configuration","arguments":{"project":"App","name":"Services","startup_projects":["Api","Worker"]}}
```

```json
{"name":"start","arguments":{"project":"App","options":{"Startup":"Services"},"debug":true}}
```

Pass `"select": false` when creating a profile to keep the current startup selection. Startup profiles group projects to run; they do not create new MSBuild configurations such as Debug or Release.

### Build report

```json
{
  "state": "idle",
  "status": "Build failed: 1 error(s), 0 warning(s)",
  "build": "failed",
  "errors": 1,
  "warnings": 0,
  "truncated": false,
  "diagnostics": [
    {
      "severity": "error",
      "file": "E:\\repo\\WebApp\\Broken.cs",
      "line": 1,
      "column": 28,
      "code": "CS0029",
      "message": "Cannot implicitly convert type 'string' to 'int'"
    }
  ],
  "running_apps": []
}
```

`build` is one of `none`, `in progress`, `succeeded`, `failed`, `stopped`. Diagnostics list
errors first, de-duplicated: those of `severity` (all by default, or only `error` or only
`warning`), at most `max_diagnostics` (default 200). `errors` and `warnings` always count all of
them, and `truncated` says whether the limit left some out.

### Live diagnostics

`get_diagnostics` answers what the project's language server finds wrong in the code as it is
now, so an agent learns what a change broke without building:

```json
{
  "errors": 2,
  "warnings": 0,
  "information": 0,
  "hints": 1,
  "complete": true,
  "truncated": false,
  "files": [
    {
      "path": "E:\\repo\\WebApp\\Program.cs",
      "diagnostics": [
        { "line": 3, "column": 18, "severity": "error", "message": "There is no argument given that corresponds to the required parameter 'c' of 'Util.Add(int, int, int)'", "code": "CS7036" }
      ]
    },
    {
      "path": "E:\\repo\\WebApp\\Util.cs",
      "diagnostics": [
        { "line": 7, "column": 24, "severity": "error", "message": "The name 'q' does not exist in the current context", "code": "CS0103" }
      ]
    }
  ]
}
```

- The four counts are of everything the server finds in `path` (default: the whole project),
  whatever is listed. `files` lists the diagnostics of `severity`: `problems` by default (the
  errors and the warnings), `all`, or only one of `error`, `warning`, `information`, `hint`.
  At most `max_diagnostics` are listed (default 100), the worst first when the limit leaves
  some out, which `truncated` says. Lines and columns are 1-based, columns in characters;
  `code` is left out when the server gives none.
- Changes made by any tool count: `edit_file` and `write_file`, an agent's own file tools, a
  `git checkout`, what the user types (unsaved too). The call waits until the server has caught
  up: until the changes on the disk have reached it, it reports no work (loading, indexing,
  `cargo check`) and it has spoken of every file whose text changed. So the usual call comes
  right after the edit, with no `path`, and takes about a second.
- `complete` is `false` when the server was still loading or working at `timeout_seconds`;
  `language_server` then says on what, as in `get_status`, and the diagnostics are the ones it
  told so far. `unconfirmed`, when present, lists the files that changed and that the server
  said nothing of within two seconds: their diagnostics are those of before the change.
- The server speaks of the files it follows: those open in the editor, those that changed on
  the disk since it started (it is handed them, 50 at once and 100 at most), and the file
  `path` names. gopls reports the rest of the project too, and so does rust-analyzer, which
  runs `cargo check` each time a file is saved and adds what the compiler finds to its own
  checks (the same problem can then come twice, worded differently). Roslyn and TypeScript's
  server answer only for followed files, so a file nobody touched that the change broke shows
  up once it is asked for by `path`, or in the next build.
- `wait_for_events` reports `diagnostics_changed` with the new counts of errors and warnings
  whenever they change, in every followed file.

### Debug state

```json
{
  "state": "paused",
  "apps": [{ "name": "ConsoleApp", "state": "paused" }],
  "watches": ["items.Count"],
  "paused": {
    "app": "ConsoleApp",
    "reason": "Paused at a breakpoint",
    "thread": 1,
    "frames": [{ "index": 0, "name": "Program.<Main>$()", "file": "/repo/ConsoleApp/Program.cs", "line": 5, "column": 5 }],
    "frame": 0,
    "locals": [
      { "name": "total", "value": "0", "type": "int" },
      { "name": "items", "value": "{System.Collections.Generic.List<int>}", "type": "System.Collections.Generic.List<int>", "expandable": true, "members": [] }
    ],
    "watches": [{ "expression": "items.Count", "value": "3", "type": "int" }]
  }
}
```

`state` is one of `not debugging`, `starting`, `running`, `paused`. Members go `depth` levels
down, at most 50 per object (`more_members` counts the rest). Frame and variable values are only
valid while the app stays paused.

### Watches

```json
{
  "paused": true,
  "frame": 0,
  "watches": [
    { "expression": "items.Count", "value": "3", "type": "int" },
    { "expression": "missing", "error": "error CS0103: The name 'missing' does not exist in the current context" }
  ]
}
```

Each watch has the value, type and members `evaluate` gives, or the `error` evaluating it gave.
When nothing is paused, `paused` is false and each watch has only its `expression`.

Tool failures (for example "already building; stop it first") come back as tool results with
`isError: true`, so the agent sees the reason.

## Behavior notes

- Calls run on the engine's thread through the same methods the window uses, exactly like
  clicking the toolbar, so the IDE shows what the agent does (Build tab, app tabs, status bar).
- `build`, `start` and `restart` keep the request open until the build ends. A large solution can
  exceed a client's tool timeout; pass `wait: false` and poll `get_build_errors` or `get_status`.
- An agent working in its own git worktree calls `open_project` with the solution file in its
  worktree, then passes the returned path as `project` to `build`, `start` and the rest, so it
  builds and runs its worktree's code. (A worktree's folder opens as a folder project, which
  has no build or run.)
- To debug: `set_breakpoints`, `start` with `debug: true`, then `get_debug_state` with
  `wait: true` until it pauses; `step`, `continue` and `evaluate` from there, `stop` to end.
  Watches (`add_watch`) come back evaluated in every later debug state, and from `get_watches`.
- The file tools take absolute paths. Without `project` they act in the project whose folder
  holds the path.
- Two worktrees of the same solution use the same ports from `launchSettings.json`, so they cannot
  run at the same time.

## Security

- Listens on `127.0.0.1` only; requests with a non-local `Origin` header are rejected.
- No authentication yet: any local process can call the tools. A token is on the roadmap.
