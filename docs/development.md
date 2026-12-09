# Development

## Prerequisites

- Rust stable (edition 2024).
- Windows: Visual Studio Build Tools with the MSVC toolset and a Windows SDK.
- .NET SDK (10 or later), to build and run the solutions you open and to run the C# language server.

## Build, run, test

```sh
cargo build                     # target/debug/code-code.exe
cargo run -- path\to\App.slnx   # run, opening a solution
cargo test                      # unit tests
cargo build --release           # optimised build
```

The build must stay warning-free (TR-70).

Diagnostic: `code-code --dump <solution>` prints the configurations, launch profiles, startable
projects and explorer item count the parser sees, without opening a window.

Rebuilding on Windows fails with "Access is denied" while `code-code.exe` is running; close it first.

## Repository layout

```
src/          the app (see architecture.md for each module)
roslyn/       an earlier Roslyn helper prototype (.NET), superseded by the Roslyn language server (D-11)
docs/         this documentation
```

`target/`, `.tmp/` (local scratch: screenshots, sample solutions, scripts), `bin/`, `obj/` and the
Roslyn project's `wwwroot/` are not committed.

## Conventions

- Keep the UI minimal; new chrome needs a reason. Match the Visual Studio dark look.
- Comments explain intent or constraints, not what the code says.
- Copy theme colors into locals before calling `&mut cx` methods (the theme borrow conflicts).
- Title-bar elements that take clicks must call `.occlude()` (see decision D-07).
- Use the design system's components (buttons, menus, `resize_handle`, resizable panels) rather
  than hand-made look-alikes.
- Workspaces reach the shell by emitting a `WorkspaceEvent`, never by calling it.
- A new concern gets its own file next to its siblings (`workspace/`, `panels/`, `ui/`), not more
  lines in `mod.rs`.
- Semantic colors come from `theme.rs`; anything two views draw alike belongs in `ui/`.
- Long-running work goes to the background executor; UI state changes stay on the UI thread.
- Commit messages: imperative subject of 50 characters or fewer, body only when it adds something.

## GPUI Kit notes

- Docs online describe 0.12; check APIs against the 0.13 sources in the cargo registry.
- Key bindings use `ctrl-`/`cmd-` (the `m!` macro), not `secondary-`.
- Import `FluentBuilder` for `.when`/`.when_some`.
- Use `on_scroll`/`ScrollEvent` (the scroll-wheel variants are deprecated).
- `use gpui_kit::*` brings a `test` macro that shadows the standard one; in test modules import
  only what you need instead of `use super::*`.

## Adding an MCP tool

1. Add it to `Tool` in `src/mcp/tools.rs`: the variant, its entry in `Tool::ALL`, its name and
   its definition (description, JSON schema).
2. Handle it in `Shell::tool` in `src/shell/tools.rs` with a method of its own, reading the
   arguments through `ToolArgs` and reusing workspace methods; return `ToolResult::Done`, or
   `ToolResult::Later` for work that finishes later.
3. Document it in [mcp.md](mcp.md).

## Adding a palette or a status bar button

- A Ctrl+P-style popup is a `PaletteDelegate` (`src/ui/palette.rs`): it supplies the rows for a
  query and the type of a choice. Show it with `Workspace::show_palette`. `panels/quick_open.rs`
  is the example.
- A status bar button is `ui::status_bar::button`. One that opens a popup above itself is
  `popup_button` with a `PopupAnchor` kept on the workspace, opened and closed with
  `Workspace::open_status_popup` / `close_status_popup`. `workspace/branch.rs` is the example.
