# Taking the chat into code-code

What an agent putting this chat into code-code (`~/Projects/code-code`) needs to know, beyond [plan.md](plan.md) phase 4. Read [decisions.md](decisions.md) D-04 to D-07 first: they say why things are the way they are.

## What there is to take

| Crate | What it is | Goes where in code-code |
| --- | --- | --- |
| `crates/core` (`agent-chat-core`) | Agentloft's thread actor and a core cut down to it: threads, turns, approvals, models, commands. | Inside the host only. |
| `crates/host` (`agent-chat-host`) | The process the agents run under: the socket, the connection loop, `bridge`. | A binary of its own, shipped beside `code-code`. |
| `crates/connect` (`agent-chat-connect`) | How a client reaches the host: `bridge` here, or `ssh <host> agent-chat-host bridge`, and starting a thread. | Used by the GUI. |
| `crates/chat-ui` (`agent-chat-ui`) | The chat view on gpui-kit 0.13: timeline, approvals, composer, pickers, find, turn map, report cards. | Used by `code-code-gui`. |
| `crates/app`, `crates/cli` | A window and a terminal chat around the above, to try it. | Not taken. They show how to start it (`crates/app/src/main.rs`). |
| `crates/workspace-hack` | An empty crate, see below. | Taken, with the `[patch]`. |

Agentloft's shared crates are git dependencies at rev `3a35dcf` (D-04).
The local copies include the ACP harness (D-08), the protocol (D-09) and the
Codex harness (D-10).

## Codex Auto permissions

When a user selects **Auto**, the host sends `approvalsReviewer: "auto_review"`
to Codex for the next turn. Codex reviews eligible requests while keeping
`workspace-write` and `on-request`. It can deny a command or ask the user for
input. This requires a Codex version that supports
[automatic approval reviews](https://learn.chatgpt.com/docs/agent-approvals-security?surface=cli).

Other explicit modes route any approval prompts to the user. **Default**
uses the Codex configuration. The host leaves configuration files alone.
Update the host where the agent runs, including remote hosts, for this
behavior to take effect.

## Things that break if missed

1. **The `[patch]` must be in code-code's root `Cargo.toml`.** Agentloft's crates depend on its `workspace-hack`, which pins gpui-component 0.9 and fails against gpui-kit 0.13. Cargo applies `[patch]` only from the root workspace, so a patch in a member crate does nothing:
   ```toml
   [patch."https://github.com/agentloft/agentloft"]
   workspace-hack = { path = "crates/<where it goes>/workspace-hack" }
   ```
2. **The host is a separate process, on tokio.** code-code's engine runs on smol on the UI thread; the harnesses need tokio (Agentloft's ADR-0010). Don't put `agent-chat-core` into the engine; start `agent-chat-host`. `Where::new` (`crates/connect/src/connection.rs`) looks for it beside the running program first, then on `PATH`; over SSH, on the other computer's `PATH`. Packaging must ship `agent-chat-host` next to `code-code`, and a remote machine needs it installed too.
3. **The view needs a tokio runtime as well.** The client's I/O runs on one (`agent_chat_ui::windows::init(runtime_handle, cx)`). Make one in `code-code-gui`'s `run` (two worker threads is enough, see `crates/app/src/main.rs`) and keep it alive as long as the app.
4. **One `AssetSource` per app.** GPUI takes a single one. The chat needs `agent_chat_ui::assets::Assets`: Lucide icons beyond gpui-kit's, the agents' logos, file icons, the spinner. code-code has its own `ui::icons::AppAssets`. Make one source that asks code-code's first and the chat's after, or the chat's icons draw as blank boxes.
5. **The chat's theme changes the app's theme.** `agent_chat_ui::theme::init` reads `~/.agent-chat/config.toml` and calls `Theme::change`, overriding what `code-code-gui`'s `theme::apply` set. In code-code, don't call it. Every copied view reads its colours from `agent_chat_ui::theme::Palette::of(cx)`. Make the palette follow code-code's theme in one place, `theme.rs`, and leave the views alone.
6. **`keymap::apply` clears and rebinds the key bindings.** It keeps everyone else's bindings, but it must run after `workspace::bind_keys`. Its key contexts are `Workspace` (find, stop, approve, deny) and `Composer` (steer), and its actions are in the `agentloft` namespace. Ctrl+F there is find in the conversation. That is fine as long as the chat view's root carries the `Workspace` context and code-code's own find binds in its own context. Check that neither takes the other's keys.
7. **`gpui_kit::init` runs once.** code-code already calls it.

## Putting the view in a panel

Today the chat opens its own window (`agent_chat_ui::windows::open_window`) with one view, `chat::ChatView`. That module is private. To embed it:

- Make `ChatView` public. Its constructor is `ChatView::new(store, window, cx)`.
- Create the store with `AppStore::new(runtime, place, open, cx)` (`crates/chat-ui/src/store.rs`). `place` is `Where` (here, or `Ssh { destination, … }`). `open` is `Open::Thread(id)` or `Open::New { dir, harness }`.
- One store is one connection to one host and shows one thread (`selected`). A panel for the Lead means one store per machine: this computer, and through SSH the others. For SSH that is `ssh <host> agent-chat-host bridge`, with the same SSH destination the remote plugin already uses.
- `windows.rs` is the example to follow: what it creates, and in what order.

## Rules for the copied code

- **Most of `chat-ui` and `core` is copied from Agentloft, not written here.** Each file's first line says from which file and whether it was changed. Those marked `unchanged` are byte-identical to upstream (check with `tail -n +2 <file> | cmp - upstream/agentloft/<path>`).
- Don't restyle copied files to code-code's rules (braces, comments, formatting), and don't run `cargo fmt` with another configuration over them. A copy kept as it is can be taken again when Agentloft changes. New code written around it follows code-code's `CLAUDE.md`.
- Modules marked `#[allow(dead_code)]` in `lib.rs` are copies that still hold what only Agentloft's full app uses. That is on purpose (D-07): don't prune them.
- To take more of Agentloft, copy from `upstream/agentloft` (clone it there at the rev in `Cargo.toml`) and say what changed in the header line. `docs/agentloft-map.md` says what is in and out.

## Licensing, before the code goes in

code-code has no `LICENSE` file yet: add Apache-2.0's text first. Credit Agentloft in the README and in third-party notices. Check the licenses of what comes along (Agentloft's `THIRD_PARTY_NOTICES.md` and `deny.toml`). The icon assets come with theirs: Material Icon Theme (MIT) and Simple Icons (CC0). See [licensing.md](licensing.md).

## Threads bound to a project's workspace

code-code's threads carry what they were made for (`Thread.ide_binding`, `role`,
`checkout_origin`, all serde-defaulted so older records load). The host makes them with
`CreateLeadThread`, `CreateProjectThread` and `CreateWorktreeThread` (deduplicated by the
binding's `request_id`), answers `GetThreadWorkspace` and `ListProjectThreads`, and makes a
thread's worktree (`core/src/worktrees.rs`) in its actor before the first message's turn, or
on `PrepareThreadWorkspace`. Each change of where a thread works raises its
`workspace_revision`. `ChooseThreadWorkspace` moves an unstarted thread made with its project's
commit pinned, as of the revision the client last heard, to its project's checkout, a worktree
of its own made at once, or a worktree of the repository made before (`WorkIn`), in one command
of its actor; it is refused, moving nothing, once the thread started or moved since. The older
`SetThreadWorkspace` goes to the same command unchecked. A client sends with `SendMessageAt`,
naming the revision it saw, so a first message never goes where the thread no longer works.
Before each turn the actor checks the workspace is still there and holds the project
(`worktrees::check_project`). A binding retried with the same `request_id` answers the thread
made, and says what it was made as (`made_as`). `SetThreadBranch` switches the folder of a
thread that is not working; turns of threads in the same checkout run together, a switch holds it
alone, and each is refused while the other holds it (`checkout_gates.rs`, per checkout root), and a thread whose branch changed
under it is told with its next message (`seen_branch`). `CountThreadChanges` counts each Git
checkout once and gives the count to each thread working there, never to a thread with no files
or whose worktree is not made. `Thread::belongs_to_project` (`loft-protocol`) is the one rule of
which threads a project's chat lists, by exact project and kind, older unbound threads by folder.

The window's store knows whose chat it is (`ChatScope`: standalone, a machine's Lead, or a
project) and how its new threads are made (`CreationState`, which the embedder sets: bound at
once, ask the person, or refused saying why); a person's **+** is a `NewThreadRequest` with its
id made at the gesture, kept through retries. When the project asks,
`StoreEvent::ConfigureThread` hands the request to the embedder, which asks where the thread
works and has the project's machine set it up (code-code's dialog, the phone's screen), then
gives the store the binding (`AppStore::start_configured`); a cancelled question makes nothing
(`chat-ui/src/project_threads.rs`). After a refused move the store holds the thread's messages
back until a move succeeds. `connect` has a function for each request.

## What the host doesn't do yet

The buttons are there, but the host answers with an error for:
- forking a thread and reverting a turn (they need Agentloft's checkpoints: `loft-core/src/forks.rs`);
- deleting a thread that works in a worktree, and worktree cleanup.

The window also lacks:
- agents' views (`show_ui`, which need Agentloft's browser);
- dictation;
- the Prompt Library.

The window has no settings of its own: prices come from the built-in table, and no models are hidden.

## Trying it

- `cargo test` covers the copied logic. The UI can only be checked by running it.
- `--agent fake` runs a turn without spending tokens: `approve` in a message opens an approval, `slow` streams slowly, `suggest:<text>` offers a next message for Tab.
- The host keeps its threads in `~/.agent-chat` (`$AGENT_CHAT_HOME`). Tests and trial runs use a scratch home of their own, never a copy of a real one: it holds the user's threads and the pids of their running agents.
