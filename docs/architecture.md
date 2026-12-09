# Architecture

## Overview

code-code is a single Rust process. One window hosts a `Shell` (the root view), which owns the
list of projects and one `Workspace` per loaded project. Builds, apps and shells run as child
processes inside pseudo-terminals. An MCP server on localhost lets agents drive the same code
paths the UI uses.

```mermaid
graph TD
    Main[main.rs: theme, keys, window] --> Shell
    Shell[Shell: project list, active project, close guard] --> Panel[ProjectsPanel]
    Shell --> WS1[Workspace: project A]
    Shell --> WS2[Workspace: project B]
    WS1 --> Tree[Solution Explorer]
    WS1 --> Docs[Editor tabs]
    WS1 --> Terms[Terminal tabs]
    Terms --> PTY[alacritty_terminal + ConPTY]
    PTY --> Dotnet[dotnet build / dotnet run / shell]
    MCP[MCP server thread] -->|tool calls| Shell
    Agent[Coding agent] -->|HTTP or stdio bridge| MCP
```

## Modules (`src/`)

The folders run from the foundation up: a module only uses the ones listed above it. (One
exception: `Workspace` places the shell's `ProjectsPanel` view in its layout.)

| Module | Responsibility |
| --- | --- |
| `main.rs` | Entry point. Applies the theme, binds keys, opens the window with `Shell`. Handles `--dump <solution>` (parser diagnostic) and `--mcp-stdio` (MCP bridge). |
| `paths.rs`, `process.rs` | Helpers with no UI: path comparison and display, finding a program on the `PATH`, killing a process tree. |
| `framing.rs` | Messages framed by a `Content-Length` header, as the debugger and the language server send them. |
| `theme.rs` | The Visual Studio dark theme and the app's named colors (accent, running, busy, error). |
| `git.rs` | Everything that runs `git`: branch, status, diff, worktrees, switching. |
| `document.rs` | Loads and saves files, preserving BOM and line endings; maps file extensions to highlighting languages. |
| `dotnet/` | The .NET side. `solution.rs` is the `Solution` model; `sln.rs`, `slnx.rs`, `project.rs` and `launch.rs` each parse one file format into it; `commands.rs` builds the `dotnet build` / `dotnet run` command lines; `debug_launch.rs` works out what the debugger starts (the built program, and what the launch profile sets); `diagnostics.rs` parses MSBuild output. |
| `project.rs` | `Project`: what a workspace has open, a .NET solution or a folder (`ProjectKind`). |
| `debugger/` | Talking to netcoredbg over the Debug Adapter Protocol: `client.rs` (`DapClient`: requests, their answers, events), `types.rs` (the message bodies read), `breakpoints.rs` (line breakpoints and how they follow edits), `adapter.rs` (finding netcoredbg), `install.rs` (downloading it on first use). No UI. |
| `language_server/` | Talking to Microsoft's Roslyn language server over the Language Server Protocol: `client.rs` (`LspClient`: requests, notifications, answers to the server's requests), `roslyn.rs` (`RoslynServer`: the handshake, opening the solution, document text, definitions), `positions.rs` (paths and `file:` URIs, UTF-16 columns), `install.rs` (finding it, or `dotnet tool install`). No UI. |
| `explorer.rs` | Scans the solution's folders (or a folder project's files) on a background thread into `Node`s, applies VS-style nesting and hidden folders, converts to tree items. |
| `terminal/` | `TerminalView`: a pseudo-terminal running a shell or command (or, for an app under the debugger, the output it is handed), its rendering, scrollback, exit tracking and output text (`keys.rs`: keyboard input, `colors.rs`: palette). |
| `mcp/` | `server.rs`: Streamable HTTP on `127.0.0.1`; `protocol.rs`: JSON-RPC messages; `tools.rs`: the `Tool` list with its schemas and `ToolArgs`; `bridge.rs`: the stdio bridge. |
| `state.rs` | `AppState`, persisted as JSON, shared by the shell and all workspaces. |
| `ui/` | Building blocks that know nothing about projects: `palette.rs` (the Ctrl+P-style popup, filled by a `PaletteDelegate`), `status_bar.rs` (status bar buttons and the popup one opens above itself), `tabs.rs`, `buttons.rs`, `popup.rs`, `prompts.rs`, `tree_row.rs`, `icons.rs`. |
| `panels/` | Self-contained panels and palette contents: `search.rs` (Find in Files), `changes.rs` (git changes), `quick_open.rs` (Go to File), `branch_picker.rs`, `debug.rs` (call stack, locals and watch values, which it asks the debugger for, as sections chosen by tabs at its bottom). They report through events and never touch the workspace. |
| `workspace/` | `Workspace`: one project's UI and state. `mod.rs` holds the struct and its layout; each concern has its file: `documents.rs`, `run.rs` (build/run state machine), `debug.rs` (the apps under the debugger: events, stepping), `breakpoints.rs` (breakpoints and the current statement in the editors), `debug_watches.rs` (watch expressions, saved per solution), `csharp.rs` (the project's language server, the C# documents it is told about, Go to Definition), `terminals.rs` (including the Debug tab), `watch.rs`, `branch.rs`, `explorer_edit.rs` (rename, new files and folders, copy and paste, drag and drop, delete in the Solution Explorer), `report.rs` (what MCP reads), `actions.rs` (commands and key bindings), `overlays.rs` (palette and status popup hosts), and the window parts `title_bar.rs`, `editor_area.rs`, `side_panel.rs`, `explorer_view.rs`, `status_bar.rs`. `tab_list.rs` is the model behind both tab strips. |
| `shell/` | `Shell` (`mod.rs`): the project list, switching, lazy loading, closing (with unsaved-changes prompts), the window close guard. `projects_panel.rs`: the left panel and its resize handle. `dependencies.rs`: installing the .NET tools while a .NET project is listed. `tools.rs`: one handler per MCP tool. |

## Threads and async work

- **UI thread:** all views and state. Everything that touches a `Workspace` or `Shell` runs here.
- **Background executor:** solution scans (`explorer::scan`), TCP readiness checks before opening
  the browser.
- **Terminal I/O threads:** one per pseudo-terminal (from `alacritty_terminal`), feeding the
  terminal grid; the view redraws on wake-ups.
- **File watcher thread (`notify`):** sends changes over a channel; the workspace debounces them
  (about 250 ms) and then reloads clean documents or rescans the tree.
- **Debugger threads:** two per app under the debugger, one writing requests to netcoredbg and
  one reading its answers and events; the UI thread awaits them.
- **Language server threads:** the same two per running Roslyn language server (one per .NET
  project with a C# document open). The reading thread also answers the server's own requests.
- **MCP threads:** one listener thread plus one thread per connection. Protocol messages
  (`initialize`, `tools/list`) are answered there; `tools/call` is sent to the UI thread over a
  channel and the connection thread blocks until the reply arrives.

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

F5 builds as above, then starts each app under its own netcoredbg instead of `dotnet run`:

1. In the background: netcoredbg is found (or downloaded, the first time), and
   `dotnet msbuild -getProperty:TargetPath` says where the built program is;
   the launch profile gives the environment (`environmentVariables`, `applicationUrl` as
   `ASPNETCORE_URLS`), the arguments and the working folder, as `dotnet run` would apply them.
2. `initialize` and `launch`; on the `initialized` event, every file's breakpoints,
   `setExceptionBreakpoints` (`user-unhandled`) and `configurationDone`.
3. The app's output arrives as `output` events and is fed to an output-only `TerminalView` (no
   pseudo-terminal, so no input). Its `exited` and `terminated` events end the tab like a
   process exit, so the run state follows the same path as without the debugger.
4. On `stopped`, `stackTrace` fills the Debug panel; the panel asks for scopes and variables
   itself and reports the frame to show, which the workspace opens and marks.

Breakpoints and the current statement live in one `DebugMarks` shared by the workspace's
editors, each of which draws its file's share through a line decoration provider. Frame and
variable ids are valid only while the app stays paused, so the panel drops answers for an
earlier stop. Stop kills each netcoredbg process tree, which takes the app with it.

## Projects and lifetimes

- `Shell.projects` holds every listed project; `workspace` is `None` until the project is first
  selected (or targeted by an MCP call), then the `Workspace` lives until the project is closed.
- Only the active workspace is rendered. Background workspaces keep their terminals, processes
  and file watchers alive.
- The `ProjectsPanel` entity is shared: every workspace places the same panel in its layout, so
  the list and its width are identical whichever project is shown.
- Workspaces ask the shell to open or close projects by emitting a `WorkspaceEvent`. The shell
  hears it once the workspace's own update is over, so it never updates a workspace that is
  currently borrowed, and a workspace knows nothing about the shell.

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
| `mcp_port` | MCP server port (default 47811). |
| `solutions[<path>]` | Per solution: `configuration`, `startup` (profile name or `project:<path>`), `open_files`, `active_file`, `run_profiles` (launch profile per project). |

Generated per solution: `<solution dir>/.vs/code-code/startup.slnf` (the solution filter used to
build several startup projects at once).

## Projects and their kinds

A project is a .NET solution (a `.sln`, `.slnx` or project file) or a folder. The kind is saved
with each project of the Projects panel. The workspace holds a `Project`; everything .NET (the
run toolbar, build, run, debug, startup and configuration, C# code intelligence) asks it for its
solution and is off without one. Files, git, search and terminals work for every kind. A
folder's explorer lists its files except `.git` and the folders git ignores
(`git ls-files --others --ignored --directory`), which the watcher ignores too.

## C# code intelligence

Each .NET workspace runs Microsoft's Roslyn language server (`roslyn-language-server`, the
.NET tool behind the C# extension for VS Code) once a C# document is open:

1. In the background: the server is found on the `PATH` or in code-code's local app data, or
   installed there with `dotnet tool install --tool-path` (the shell already did that at start
   while a .NET project is listed).
2. `initialize` (the solution's folder as the workspace folder), `initialized`, then
   `solution/open` (or `project/open` for a project file). Once that is sent, every open C#
   document goes over with `didOpen`; edits send the whole text (`didChange`), closing sends
   `didClose`, and a rename closes the old path and opens the new one.
3. The server reports `workspace/projectInitializationComplete` when the solution has loaded.
4. Each C# editor has a `DefinitionProvider` that asks `textDocument/definition` (F12,
   Ctrl+click, the context menu). The editor hands the target to the workspace's
   `show_document` handler, which opens the file (a temporary one for decompiled framework
   source) and puts the caret there. Columns are UTF-16 on the wire and converted both ways.

The server ends with its project, and when the app quits.
