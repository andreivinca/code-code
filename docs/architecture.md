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

| Module | Responsibility |
| --- | --- |
| `main.rs` | Entry point. Applies the Visual Studio dark theme, binds keys, opens the window with `Shell`. Handles `--dump <solution>` (parser diagnostic) and `--mcp-stdio` (MCP bridge). |
| `shell.rs` | `Shell`: the project list, switching, lazy loading, closing (with unsaved-changes prompts), the window close guard, MCP tool dispatch. `ProjectsPanel`: the left panel, its resize handle and git branch detection. |
| `workspace.rs` | `Workspace`: one project's UI and state: title bar (☰ menu, document tabs, run toolbar), Solution Explorer, editor area, terminal panel, status bar, file watching, build/run orchestration, and the data MCP reads. |
| `solution.rs` | Parses `.sln`/`.slnx`/project files, `launchSettings.json`, `.csproj.user`, `.slnLaunch(.user)` into a `Solution`. |
| `explorer.rs` | Scans the solution's folders on a background thread into `Node`s, applies VS-style nesting and hidden folders, converts to tree items. |
| `document.rs` | Loads and saves files, preserving BOM and line endings; maps file extensions to highlighting languages. |
| `runner.rs` | Builds the `dotnet build` / `dotnet run` command lines, writes the startup solution filter, kills process trees, parses MSBuild diagnostics. |
| `terminal.rs` | `TerminalView`: a pseudo-terminal running a shell or command, its rendering, keyboard input, scrollback, exit tracking and output text. |
| `state.rs` | `AppState`, persisted as JSON, shared by the shell and all workspaces. |
| `mcp.rs` | MCP server (Streamable HTTP on `127.0.0.1`), tool definitions, and the stdio bridge. |

## Threads and async work

- **UI thread:** all views and state. Everything that touches a `Workspace` or `Shell` runs here.
- **Background executor:** solution scans (`explorer::scan`), TCP readiness checks before opening
  the browser.
- **Terminal I/O threads:** one per pseudo-terminal (from `alacritty_terminal`), feeding the
  terminal grid; the view redraws on wake-ups.
- **File watcher thread (`notify`):** sends changes over a channel; the workspace debounces them
  (about 250 ms) and then reloads clean documents or rescans the tree.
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

## Projects and lifetimes

- `Shell.projects` holds every listed project; `workspace` is `None` until the project is first
  selected (or targeted by an MCP call), then the `Workspace` lives until the project is closed.
- Only the active workspace is rendered. Background workspaces keep their terminals, processes
  and file watchers alive.
- The `ProjectsPanel` entity is shared: every workspace places the same panel in its layout, so
  the list and its width are identical whichever project is shown.
- Workspaces ask the shell to open or close projects through `window.defer`, so the shell never
  updates a workspace that is currently borrowed.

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

## Roslyn helper (planned)

`roslyn/VsMini.Roslyn` is a .NET 10 project referencing Roslyn workspaces, MSBuild.Locator and
the solution persistence library. The plan is a stdio sidecar (JSON-RPC or LSP) that loads the
solution with `MSBuildWorkspace` and answers definition, references, implementation, hover,
completion and diagnostics requests; the editor wires them through gpui-component's
definition, hover and completion providers. It still references Photino and holds an unused
Monaco copy from an earlier prototype (not committed).
