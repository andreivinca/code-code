# code-code

A minimal, fast Visual Studio-style IDE for .NET solutions, written in Rust on
[GPUI Kit](https://gpui-kit.com) (Zed's GPU UI framework). Code intelligence
will come from Roslyn (see `roslyn/`).

## What works

- Opens `.sln`, `.slnx` or a project file (`File > Open Solution`, or pass the path).
- **Projects** panel on the left: each opened solution or folder (e.g. a git
  worktree) is a project with its own open files, terminals, running apps,
  Solution Explorer and run settings. Switching keeps everything alive in the
  background; a dot shows projects that are building (orange) or running
  (green). Projects load on first selection and are restored on start.
- Solution Explorer: solution folders, projects, files (VS-style nesting,
  `bin`/`obj`/`node_modules` hidden), startup projects in bold, context menus.
- Editor tabs with syntax highlighting (tree-sitter), find/replace (Ctrl+F),
  keeps each file's BOM and line endings, reloads files changed on disk by
  other tools (unless you have unsaved edits).
- Run toolbar like Visual Studio: Debug/Release, startup selection from
  `.slnLaunch` / `.slnLaunch.user` profiles and startable projects, launch
  profile (http/https) per project, Start / Stop / Restart / Build.
- F5 builds the startup projects (one parallel build through a generated
  `.vs/code-code/startup.slnf`) in a **Build** terminal tab, then starts each
  project with `dotnet run --no-build` and its launch profile in its own tab,
  and opens the browser once the app accepts connections (if the profile asks).
- Terminal panel at the bottom with tabs: **+** opens a new shell (PowerShell
  on Windows, `$SHELL` elsewhere) in the solution folder; full colors,
  scrollback, paste. Double-click a build error line to jump to it.
- Remembers the open projects and, per project, the configuration, startup
  selection and open files.

## Shortcuts

| Key | Action |
| --- | --- |
| F5 / Ctrl+F5 | Start (no debugger yet: both start without debugging) |
| Shift+F5 | Stop |
| Ctrl+Shift+F5 | Restart |
| Ctrl+Shift+B | Build solution |
| Ctrl+S / Ctrl+Shift+S | Save / Save all |
| Ctrl+Shift+O / Ctrl+O | Open solution / file |
| Ctrl+F4, Ctrl+Tab | Close tab, next tab |
| Ctrl+` / Ctrl+Shift+` | Toggle terminal panel / new terminal |
| Ctrl+[ | Select the current file in Solution Explorer |

## MCP server (for coding agents)

While code-code runs it serves [MCP](https://modelcontextprotocol.io) on
`http://127.0.0.1:47811/mcp` (Streamable HTTP, localhost only; ☰ > File > Copy
MCP Server URL). The port is `mcp_port` in `%APPDATA%\code-code\state.json`.

| Tool | What it does |
| --- | --- |
| `list_projects` | Open projects with path, git branch and idle/building/running |
| `get_status` | Configuration, startup selection and options, open files, terminal tabs |
| `build` | Build the solution or the startup projects; returns errors/warnings with file, line, column |
| `get_build_errors` | Errors and warnings of the last build |
| `start` / `restart` / `stop` | F5 / Ctrl+Shift+F5 / Shift+F5 |
| `get_terminal_output` | Text of a terminal tab (an app's console, the build, a shell) |
| `set_startup` | Pick a launch profile or project, and/or the configuration |
| `open_file` | Show a file at a line/column, switching to its project |

Tools take an optional `project` (name, git branch or solution path); the
default is the project shown in the IDE. `build`, `start` and `restart` wait
for the build to finish (`wait: false` returns at once).

Clients that connect over HTTP:

```sh
claude mcp add --transport http code-code http://127.0.0.1:47811/mcp
```

```json
{ "mcpServers": { "code-code": { "url": "http://127.0.0.1:47811/mcp" } } }
```

Clients that only launch servers as commands use the stdio bridge, which
relays to the running code-code:

```json
{ "mcpServers": { "code-code": { "command": "E:\\vsMini\\target\\debug\\code-code.exe", "args": ["--mcp-stdio"] } } }
```

## Build

Requires Rust (stable) and, on Windows, the MSVC build tools + Windows SDK.
Users of the built app only need the .NET SDK.

```sh
cargo run --release -- path/to/YourSolution.slnx
cargo test
```

Diagnostics: `code-code --dump <solution>` prints what the solution parser sees.
