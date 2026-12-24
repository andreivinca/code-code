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
cargo test --locked --workspace       # include mobile and platform crates
cargo build --release                 # optimised build
```

The chat's agents run in `agent-chat-host` (`crates/agent-chat/host`), which code-code looks
for beside its executable, then on the `PATH`. `cargo build` builds it with the rest, into the
same `target/` folder.

The engine and the MCP server build and test without a display; only the desktop app needs one
to run.

`cargo run --no-default-features --features sql -- tui [path]` runs the terminal UI without
building the desktop, as the headless install does. It shows the code-code you use, when that one
speaks the same protocol, and its agents are real ones: to
try a change apart from both, give it `XDG_RUNTIME_DIR`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `AGENT_CHAT_HOME` and
`HOME` of its own. The chat's host has a scripted agent, `fake`, whose prompts choose what it
does (`approve`, `question`, `slow`, `bgagents`).

The build must stay warning-free (TR-70).

Diagnostic: `code-code --dump <solution>` prints the configurations, launch profiles, startable
projects and explorer item count the parser sees, without opening a window.

A build has code-code.com under its own name: on Windows run
`target\debug\code-code-console.exe tui [path]`, or `cargo run -- tui [path]`, as cargo waits.

Rebuilding on Windows fails with "Access is denied" while `code-code.exe` is running; close it first.

## Repository layout

```
crates/core/  the engine, with no UI (see architecture.md for each module)
crates/mcp/   the MCP server and its tools
crates/gui/   the desktop app
crates/tui/   the terminal UI (`code-code tui`)
crates/tui-kit/  what the terminal UI and its chat are drawn with
crates/storage/  file replacement shared by the engine, phone, chat host and SQL plugin
crates/checkout/  shared Git checkout locks
crates/document-ui/  document views shared by the desktop and phone
crates/form-ui/  shared editing state for plugin forms
crates/view-ui/  a plugin's grids, texts and results, shared by the desktop and phone
crates/terminal-ui/  terminal views
crates/touch-kit/  controls shared by the phone and chat
crates/remote-protocol/  messages and framing shared by remote clients and hosts
crates/remote-client/  client for a remote engine over SSH or another stream
crates/chat/  the projects' chats, on the chat's crates below
crates/agent-chat/  the chat, taken from Agentloft (docs/agent-chat): core and host (the
              agent-chat-host program, which runs the agents), connect, chat-ui (the view),
              chat-tui (the view in a terminal), chat-model (the rules both follow)
crates/plugins/dotnet/  the .NET plugin (solutions, dotnet, netcoredbg, Roslyn)
crates/plugins/nodejs/  the Node.js plugin (package.json scripts, js-debug, TypeScript)
crates/plugins/go/  Go modules and debugging with Delve
crates/plugins/rust/  Cargo workspaces and debugging with CodeLLDB
crates/plugins/sql/  PostgreSQL and SQL Server projects
crates/plugins/remote/  remote projects, replicas and tunnels
mobile/       the shared phone app, desktop preview and platform builds
src/          the code-code binary: the commands (`command_line.rs`) and the service (`service.rs`);
              and code-code.com of the Windows packages (`console.rs`)
docs/         this documentation
```

`target/`, `.tmp/` (local scratch: screenshots, sample solutions, scripts), `bin/` and `obj/`
are not committed.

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
  than keeping its own copy. The desktop app's `WorkspaceView::send` changes the
  workspace and reconciles the view at once.
- Workspace views reach the shell by emitting a `WorkspaceEvent`, never by calling it.
- A new concern gets its own file next to its siblings (`workspace/`, `panels/`, `ui/`), not more
  lines in `mod.rs`.
- Semantic colors come from `theme.rs`; anything two views draw alike belongs in `ui/`.
- Blocking work goes to `runtime::background`; engine state changes stay on the engine's thread,
  in tasks that hold a `WeakModel` across their awaits.
- Commit messages: imperative subject of 50 characters or fewer, body only when it adds something.

## GPUI Kit notes

- Check APIs against the GPUI Kit version in `Cargo.lock` and its source in the Cargo registry.
- Key bindings use `ctrl-`/`cmd-` (the `m!` macro), not `secondary-`.
- Import `FluentBuilder` for `.when`/`.when_some`.
- Use `on_scroll`/`ScrollEvent` (the scroll-wheel variants are deprecated).
- `use gpui_kit::*` brings a `test` macro that shadows the standard one; in test modules import
  only what you need instead of `use super::*`.
- A test finds and clicks only elements registered with `.test_support()` (buttons register
  themselves); an id that only an ancestor of registered elements has is not found.

## Adding an MCP tool

1. Add its variant to `Tool` in `crates/mcp/src/tools/mod.rs`; the tool's name is the variant's
   in snake_case. The compiler then asks for the rest:
   - its `Class` in `Tool::class`: what a call acts on (nothing of a project, a project's
     entry, its owner, the workspace the caller's thread works in, or what a workspace shows
     here), what it needs of the project, and `.ui()` when it only changes what the window
     shows. `tools/class.rs` names the classes there are;
   - its title, description and JSON schema in `tools/definitions.rs`. What an argument is when
     a call leaves it out goes in `tools/defaults.rs`, which the schema and the handler share.
2. Handle it in `server_tool` in `crates/mcp/src/handlers/mod.rs`, with a function of its own in
   the handler file for what it acts on, reading the arguments through `ToolArgs` and acting
   on the `Target` the call was routed to, never on the project the IDE shows. Paths go
   through the target (`Target::path`, `Target::file`), which refuses one outside it. A call
   that waits for the engine awaits `wait_until`. Its JSON goes in `reports.rs` when another
   tool answers the same way.
3. Document it in [mcp.md](mcp.md) and the website's list, `website/src/site/tools.ts`.

## Testing threads' workspaces

What a thread works in crosses the chat's host, the engine, the MCP server, the remote protocol
and three clients, so its tests sit where each rule is decided, on real Git repositories in
temporary folders and fake agents, never on the user's chat home:

- the host (`crates/agent-chat/core`): revisions of where a thread works, moves before the first
  message, refusals once it started, branch switches of shared checkouts;
- the engine (`ide/thread_workspaces`, `ide/close.rs`): which workspace a thread resolves to,
  sharing a checkout, retargeting, closing what was reviewed;
- the MCP server (`handlers/tests.rs`): what a thread's agent acts on whatever the IDE shows, and
  what an external client acts on;
- the remote plugin and protocol: old and new layouts, two clients, late answers;
- the window (`crates/gui/src/shell/tests.rs` holds the fixture, `shell/tests/` a file per
  topic): clicked through on GPUI's test platform, no display needed, with a host inside the
  test (`Ide::reach_chat_here`) whose agent answers at once: the chat and the IDE below it show
  the same thread, the last one picked, in the folder it works in, with its Changes, files and
  commands there, and a notice where it cannot;
- the window shortcuts (`crates/gui/src/shell/tests/program.rs`) use a test plugin. Build and
  Run execute Git in the selected checkout. F5 reaches debugger setup there and stops before
  starting an adapter. Both run shortcuts are blocked behind a workspace notice.
- the phone (`mobile/rust/src/phone/tests.rs` holds the fixture, `phone/tests/` a file per
  topic): tapped through on the scripted machine, which answers threads' requests as code-code
  does, with core's own choices and checks.

Before handing work over, run:

```sh
cargo check --locked -p code-code --no-default-features
cargo check --locked -p code-code --no-default-features --features sql
cargo clippy --locked --workspace --all-targets
cargo test --locked --workspace -j 3 --no-fail-fast
cargo test --locked -p code-code-mobile --features preview --lib
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --exclude agent-chat-core
git diff --check
```

A scripted or unit test is evidence for what it runs only: check the window, Android, iOS and
SSH by hand, and say which were not checked.

## Adding a project plugin

See "Adding a plugin" in [architecture.md](architecture.md#adding-a-plugin): a crate under
`crates/plugins/` implementing `ProjectPlugin` and `ProjectModel`, added to the workspace
members and registered in `plugins()` in `src/main.rs`. Its MCP tools come from
`ProjectPlugin::agent_tools` and `ProjectModel::call_agent_tool`. Document them in
[mcp.md](mcp.md) and `website/src/site/tools.ts`. If a tool reads or writes files directly,
return their absolute paths from `ProjectModel::agent_tool_paths`, including destinations
derived from project settings. MCP checks the paths against the thread's workspace before invoking the tool.

## Adding a palette or a status bar button

- A Ctrl+P-style popup is a `PaletteDelegate` (`crates/gui/src/ui/palette.rs`): it supplies the
  rows for a query and the type of a choice. Show it with `WorkspaceView::show_palette`.
  `palettes/quick_open.rs` is the example.
- A status bar button is `ui::status_bar::button`. One that opens a popup above itself keeps a
  `PopupAnchor` on the view, opened and closed with `WorkspaceView::open_status_popup` /
  `close_status_popup`. The status message's details (`workspace/status_bar.rs`) are the example.
