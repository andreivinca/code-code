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
- Headless engine (D-13): everything above lives in `code-code-core`; the desktop app and the
  MCP server are frontends of it, and `code-code serve` runs it as a service with no window.
- Project plugins (D-14): everything .NET lives in the `code-code-dotnet` plugin (open entry,
  icon, tools, explorer, run menu, build/run/debug, Roslyn, its MCP tool); the engine, the
  window and the MCP server only know the plugin traits.

## Next

1. **Node.js plugin**: open a folder with a `package.json` as a Node.js project (scripts as the
   run menu, npm/pnpm/yarn, the JavaScript debugger, a TypeScript language server).
2. **Roslyn code intelligence, next** (BR-24): find references (Shift+F12), go to implementation
   (Ctrl+F12), hover, completion and diagnostics, through the same language server as go to
   definition. Decide whether to delete the superseded `roslyn/VsMini.Roslyn` prototype.
3. **Terminal performance** (TR-34): keep the UI responsive while a large build streams output.
4. **Terminal mouse reporting** for programs that ask for clicks.
5. **Error list** panel (BR-35).
6. **MCP:** authentication token; more code-intelligence tools (references) (BR-52).
7. **Go To All** / find in files.
8. **Debugger, next steps** (BR-36): conditional breakpoints, Watch, values on hover, a Breakpoints
   list, other threads' stacks.
9. **macOS and Linux** builds (TR-02).

## Ideas

- A terminal UI (TUI) frontend over the same engine.
- Shortcuts to switch projects (for example Ctrl+Alt+1…9) and drag to reorder them.
- Hide/show the Projects panel.
- An "all tabs" dropdown when many documents are open.

## Known issues

- The UI gets sluggish while a terminal receives very heavy output (for example a full build of a
  100-project solution).
- Worktrees of the same solution share the ports in `launchSettings.json`, so only one can run at a time.
- MCP calls that wait for long builds can exceed a client's tool timeout; use `wait: false`.
- A document was once seen marked as unsaved without a visible edit; not reproduced or
  confirmed yet.
