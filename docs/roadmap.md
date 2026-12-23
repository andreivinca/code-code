# Roadmap

## Done

- Solutions: `.sln`, `.slnx`, project files, folders; launch settings and `.slnLaunch` profiles.
- Projects panel: several solutions/worktrees, each with its own live workspace; git branch;
  run-state dots; lazy loading; restored on start; resizable.
- Solution Explorer with VS-style nesting, hidden build folders, context menus, live updates.
- Editor tabs with highlighting, BOM/line-ending preservation, external reload, close guards.
- F5 loop: configuration, startup and launch profile selection; one parallel build; one terminal
  per app; browser when ready; Stop/Restart; jump to build errors.
- Terminal panel with tabs, colors, scrollback, paste, selecting and copying (BR-42); agents
  select lines and read the user's selection over MCP.
- Debugger through netcoredbg (BR-36): breakpoints, stepping, Break All, call stack, locals,
  watches, unhandled exceptions.
- MCP server (HTTP + stdio bridge) with build, run, status, output, startup, open-file and
  debugging tools.
- Folder projects: any folder opens as a project of its own kind (files, git, search,
  terminals); the project kind is saved with it.
- Go to definition (F12, Ctrl+click, MCP `go_to_definition`) from Microsoft's Roslyn language
  server, installed with `dotnet tool install`; the .NET tools install at start while a .NET
  project is listed.
- Code intelligence for agents from the same language servers: a file's outline, hover and the
  project's symbols by name (MCP `get_file_outline`, `get_hover`, `search_symbols`).
- Headless engine (D-13): everything above lives in `code-code-core`; the desktop app and the
  MCP server are frontends of it, and `code-code serve` runs it as a service with no window.
- One core per machine (D-38): the desktop and the terminal UI show the `code-code serve` running
  there, starting it when none runs; `code-code status` and `stop`; a headless install on Linux.
- Project plugins (D-14): everything .NET lives in the `code-code-dotnet` plugin (open entry,
  icon, tools, explorer, run menu, build/run/debug, Roslyn, its MCP tool); the engine, the
  window and the MCP server only know the plugin traits.
- Node.js packages (D-15): a folder with a `package.json` opens as a package; its scripts in
  the run toolbar with npm/pnpm/yarn/bun, dependencies installed before the first run, the
  `build` script and its TypeScript errors, debugging every process through js-debug, Go to
  Definition from TypeScript 7's language server.
- Go modules and Cargo packages (D-17): their `main` packages / binaries and examples in the
  run toolbar with Debug/Release, `go build` / `cargo build` and their errors, debugging
  through Delve / CodeLLDB, Go to Definition from gopls / rust-analyzer.
- Command palette (Ctrl+Shift+P) over the app's commands.
- Remote projects (D-16): `RemotePlugin`s add projects of other machines; the
  `code-code-remote` plugin reaches another code-code over ssh, with a shared live workspace,
  an Add Project palette flow and MCP tools that are forwarded there.
- MCP parity with the window: agents read and edit files through the editor (live in every
  window), save and close them, search, list the explorer and run its row actions, read the git
  changes, switch branches and close projects, on this machine's projects and remote ones alike.
- Agents wait for events (builds, apps, the debugger, saves, branch switches) instead of
  polling, and read the user's editor context (file, caret, selection), also as
  `code-code context` for hooks.
- The Lead: one chat per machine, left of the Projects panel, with the agents leading the
  work there, in its home folder (also `project: "@lead"` over MCP); the panels can be hidden.
- Other machines: add a machine instead of single projects; picking it shows its projects,
  kept in step with the ones it has open, and its Lead, to talk to (`machine` over MCP).
  Search and group by machine in the Projects panel.
- Machines of machines (D-19): follow the Lead to a machine another machine added, through
  that machine's code-code (`../buildbox`), and back.
- Drag tabs to reorder them: documents and the bottom panel's terminals.
- References (D-23): a row above each type and member with how many places use it, an eye
  (or Shift+F12) that lists them, and MCP `find_references` (BR-24, BR-52).
- Go to implementation (Ctrl+F12, MCP `go_to_implementation`): one implementation opens,
  several are listed to choose from (BR-24).
- Semantic edits for agents, through the language server: rename a symbol everywhere
  (`rename_symbol`), read and change a declaration by its name (`get_symbol`, `edit_symbol`),
  quick fixes and refactorings (`get_code_actions`, `apply_code_action`), and
  `code-code hook post-edit`, which hands an agent the errors its own edit made (BR-24).
- Live diagnostics for agents (D-24): MCP `get_diagnostics` answers what the language server
  finds wrong right after a change, without a build, and `wait_for_events` reports
  `diagnostics_changed` (BR-24, BR-52).

- SQL servers (D-26, D-27): PostgreSQL and SQL Server servers as projects, their databases in
  the right panel, queries with autocomplete and results under each query, Select Top,
  Edit Top with inline editing, Design, Script as..., and MCP tools for all of it; plugins can
  show forms, trees, grids and runnable texts.

## Next

1. **Roslyn code intelligence, next** (BR-24): hover, completion and the diagnostics in the
   editor (agents have them, D-24),
   through the same language server as go to definition.
2. **Terminal performance** (TR-34): keep the UI responsive while a large build streams output.
3. **Terminal mouse reporting** for programs that ask for clicks.
4. **Error list** panel (BR-35).
5. **MCP:** authentication token.
6. **Go To All** / find in files.
7. **Debugger, next steps** (BR-36): conditional breakpoints, Watch, values on hover, a Breakpoints
   list, other threads' stacks.
8. **macOS and Linux** builds (TR-02).

## Ideas

- The terminal UI (`code-code tui`), what the desktop has and it lacks: SQL servers' database
  tree, editing grids, pictures, subagents in a tab, settings a plugin asks for a new thread,
  code completion and errors in the editor; Windows.
- Shortcuts to switch projects (for example Ctrl+Alt+1…9) and drag to reorder them.
- Hide/show the Projects panel.
- An "all tabs" dropdown when many documents are open.

## Known issues

- Remote projects: two frontends typing in the same document at the same moment resolve by
  resending the whole text; while no UI is open, a machine that asks for a password cannot be
  reached (there is no window to ask in).
- A program in a terminal asking to read the clipboard (OSC 52) gets nothing, on this machine too
  since the UIs show its core from a process of their own.
- Text typed and not saved lives in the core: when it is killed, rather than stopped, that text is
  lost, though the UI still had it, and the UI says so.
- A machine added in one UI reaches another open UI by its name only: where code-code is on it,
  when not on its `PATH`, has to be given there again.

- The UI gets sluggish while a terminal receives very heavy output (for example a full build of a
  100-project solution).
- Worktrees of the same solution share the ports in `launchSettings.json`, so only one can run at a time.
- MCP calls that wait for long builds can exceed a client's tool timeout; use `wait: false`.
- SQL servers: not yet tried against live PostgreSQL and SQL Server servers; the password is
  kept in a file only you can read, not in the system keyring.
- A document was once seen marked as unsaved without a visible edit; not reproduced or
  confirmed yet.
