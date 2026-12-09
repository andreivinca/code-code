# Roadmap

## Done

- Solutions: `.sln`, `.slnx`, project files, folders; launch settings and `.slnLaunch` profiles.
- Projects panel: several solutions/worktrees, each with its own live workspace; git branch;
  run-state dots; lazy loading; restored on start; resizable.
- Solution Explorer with VS-style nesting, hidden build folders, context menus, live updates.
- Editor tabs with highlighting, BOM/line-ending preservation, external reload, close guards.
- F5 loop: configuration, startup and launch profile selection; one parallel build; one terminal
  per app; browser when ready; Stop/Restart; jump to build errors.
- Terminal panel with tabs, colors, scrollback, paste.
- Debugger through netcoredbg (BR-36): breakpoints, stepping, Break All, call stack, locals,
  watches, unhandled exceptions.
- MCP server (HTTP + stdio bridge) with build, run, status, output, startup, open-file and
  debugging tools.

## Next

1. **Roslyn code intelligence** (BR-24): turn `roslyn/VsMini.Roslyn` into a stdio sidecar using
   `MSBuildWorkspace`; wire F12, Shift+F12, Ctrl+F12, hover, completion and diagnostics into the
   editor. Remove Photino and the unused Monaco copy from that project (decide first).
2. **Terminal performance** (TR-34): keep the UI responsive while a large build streams output.
3. **Terminal selection and copy** (BR-42), then mouse reporting.
4. **Error list** panel (BR-35).
5. **MCP:** authentication token; code-intelligence tools once Roslyn is in (BR-52).
6. **Go To All** / find in files.
7. **Debugger, next steps** (BR-36): conditional breakpoints, Watch, values on hover, a Breakpoints
   list, other threads' stacks.
8. **macOS and Linux** builds (TR-02).

## Ideas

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
