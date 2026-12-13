# Development

## Prerequisites

- Rust stable (edition 2024).
- Windows: Visual Studio Build Tools with the MSVC toolset and a Windows SDK.
- .NET SDK (10 or later), to build and run the solutions you open and to run the C# language server.

## Build, run, test

```sh
cargo build                           # target/debug/code-code.exe
cargo run -- path\to\App.slnx         # run, opening a solution
cargo run -- serve path\to\App.slnx   # run headless: the engine and the MCP server, no window
cargo test                            # unit tests of every crate
cargo build --release                 # optimised build
```

The chat's agents run in `agent-chat-host` (`crates/agent-chat/host`), which code-code looks
for beside its executable, then on the `PATH`. `cargo build` builds it with the rest, into the
same `target/` folder.

The engine and the MCP server build and test without a display; only the desktop app needs one
to run.

The build must stay warning-free (TR-70).

Diagnostic: `code-code --dump <solution>` prints the configurations, launch profiles, startable
projects and explorer item count the parser sees, without opening a window.

Rebuilding on Windows fails with "Access is denied" while `code-code.exe` is running; close it first.

## Repository layout

```
crates/core/  the engine, with no UI (see architecture.md for each module)
crates/mcp/   the MCP server and its tools
crates/gui/   the desktop app
crates/chat/  the projects' chats, on the chat's crates below
crates/agent-chat/  the chat, taken from Agentloft (docs/agent-chat): core and host (the
              agent-chat-host program, which runs the agents), connect, chat-ui (the view)
crates/plugins/dotnet/  the .NET plugin (solutions, dotnet, netcoredbg, Roslyn)
crates/plugins/nodejs/  the Node.js plugin (package.json scripts, js-debug, TypeScript)
src/          the code-code binary: window, `serve`, `--dump`, `--mcp-stdio`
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
- Behavior belongs in the engine (`crates/core`); frontends show its state and call its methods.
  If the window and an MCP tool would both need it, it is engine code. The engine never depends
  on a UI crate and never asks the user anything.
- A frontend that changes the engine reads it again when the engine says so (`Event`), rather
  than keeping its own copy. The desktop app's `WorkspaceView::update_model` changes the
  workspace and reconciles the view at once.
- Workspace views reach the shell by emitting a `WorkspaceEvent`, never by calling it.
- A new concern gets its own file next to its siblings (`workspace/`, `panels/`, `ui/`), not more
  lines in `mod.rs`.
- Semantic colors come from `theme.rs`; anything two views draw alike belongs in `ui/`.
- Blocking work goes to `runtime::background`; engine state changes stay on the engine's thread,
  in tasks that hold a `WeakModel` across their awaits.
- Commit messages: imperative subject of 50 characters or fewer, body only when it adds something.

## GPUI Kit notes

- Docs online describe 0.12; check APIs against the 0.13 sources in the cargo registry.
- Key bindings use `ctrl-`/`cmd-` (the `m!` macro), not `secondary-`.
- Import `FluentBuilder` for `.when`/`.when_some`.
- Use `on_scroll`/`ScrollEvent` (the scroll-wheel variants are deprecated).
- `use gpui_kit::*` brings a `test` macro that shadows the standard one; in test modules import
  only what you need instead of `use super::*`.

## Adding an MCP tool

1. Add it to `Tool` in `crates/mcp/src/tools.rs`: the variant, its entry in `Tool::ALL`, its
   name and its definition (description, JSON schema).
2. Handle it in `call_tool` in `crates/mcp/src/handlers/mod.rs`, with a function of its own in
   the handler file for what it acts on, reading the arguments through `ToolArgs` and calling
   engine methods. A call that waits for the engine awaits `wait_until`. Its JSON goes in
   `reports.rs` when another tool answers the same way.
3. Document it in [mcp.md](mcp.md) and the README's tool table.

## Adding a project plugin

See "Adding a plugin" in [architecture.md](architecture.md#adding-a-plugin): a crate under
`crates/plugins/` implementing `ProjectPlugin` and `ProjectModel`, added to the workspace
members and registered in `plugins()` in `src/main.rs`. Its MCP tools come from
`ProjectPlugin::agent_tools` and `ProjectModel::call_agent_tool`; document them in
[mcp.md](mcp.md).

## Adding a palette or a status bar button

- A Ctrl+P-style popup is a `PaletteDelegate` (`crates/gui/src/ui/palette.rs`): it supplies the
  rows for a query and the type of a choice. Show it with `WorkspaceView::show_palette`.
  `panels/quick_open.rs` is the example.
- A status bar button is `ui::status_bar::button`. One that opens a popup above itself is
  `popup_button` with a `PopupAnchor` kept on the view, opened and closed with
  `WorkspaceView::open_status_popup` / `close_status_popup`. `workspace/branch.rs` is the example.
