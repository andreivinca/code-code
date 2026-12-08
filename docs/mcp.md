# MCP server

While code-code runs it serves the [Model Context Protocol](https://modelcontextprotocol.io) so
coding agents can drive the F5 loop: build and read errors, start and stop apps, read their
output.

## Connecting

- **Endpoint:** `http://127.0.0.1:47811/mcp` (Streamable HTTP, JSON responses).
  ☰ > File > Copy MCP Server URL copies it.
- **Port:** `mcp_port` in `%APPDATA%\code-code\state.json`. If the port is taken (for example by
  a second code-code window), the status bar says so and the IDE runs without MCP.
- **Stdio bridge:** `code-code --mcp-stdio` relays newline-delimited JSON-RPC from stdin to the
  running code-code, for clients that only launch servers as commands. When code-code is not
  running, requests get a clear error instead of hanging.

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

## Choosing the project

Most tools take an optional `project`: a project's **name**, its **git branch** or its
**solution path**. Without it, the tool acts on the project shown in the IDE. A name shared by
several worktrees is rejected with the list of paths to use instead. Projects that are listed
but not loaded yet are loaded on demand (without switching the UI).

## Tools

| Tool | Arguments | Result |
| --- | --- | --- |
| `list_projects` | none | Each project's name, path, branch, active/loaded flags and state (`idle`, `building`, `running`, `not loaded`). |
| `get_status` | `project` | State, status text, configuration and options, startup and its options (launch profiles, startable projects), last build counts, open files, terminal tabs (index, title, kind, running, exit code). |
| `build` | `project`, `target` (`solution` or `startup`), `rebuild`, `wait` (default true), `timeout_seconds` (default 600) | Build report (below). |
| `get_build_errors` | `project` | Build report of the last build. |
| `start` | `project`, `wait`, `timeout_seconds` | F5. With `wait`, returns after the build: either the apps are running or the errors. |
| `restart` | `project`, `wait`, `timeout_seconds` | Stop, then start. |
| `stop` | `project` | Ends the build and all started apps; returns the build report. |
| `get_terminal_output` | `project`, `terminal` (tab title or index; default the selected tab), `tail_lines` (default 200, 0 = all) | Title, running, exit code, total line count, text. |
| `set_startup` | `project`, `startup` (launch profile or project name), `configuration` | The new status. |
| `open_project` | `path` (required) | Opens a solution, or a folder such as a git worktree, as a project and shows it. A worktree folder without a solution at its top opens the same solution as an open project of that repository. Returns the project's path to pass as `project`. |
| `list_worktrees` | `project` | The git worktrees of the project's repository: path, branch, and the project open for it, if any. |
| `open_file` | `path` (required), `line`, `column`, `project` | Shows the file in its project (the project whose folder contains it, unless given) and switches the UI to it. |

### Build report

```json
{
  "state": "idle",
  "status": "Build failed: 1 error(s), 0 warning(s)",
  "build": "failed",
  "errors": 1,
  "warnings": 0,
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
errors first, de-duplicated, at most 200.

Tool failures (for example "already building; stop it first") come back as tool results with
`isError: true`, so the agent sees the reason.

## Behavior notes

- Calls run on the UI thread, exactly like clicking the toolbar, so the IDE shows what the agent
  does (Build tab, app tabs, status bar).
- `build`, `start` and `restart` keep the request open until the build ends. A large solution can
  exceed a client's tool timeout; pass `wait: false` and poll `get_build_errors` or `get_status`.
- An agent working in its own git worktree calls `open_project` with the worktree's path, then
  passes the returned path as `project` to `build`, `start` and the rest, so it builds and runs
  its worktree's code. People switch the same way from the branch button in the status bar.
- Two worktrees of the same solution use the same ports from `launchSettings.json`, so they cannot
  run at the same time.

## Security

- Listens on `127.0.0.1` only; requests with a non-local `Origin` header are rejected.
- No authentication yet: any local process can call the tools. A token is on the roadmap.
