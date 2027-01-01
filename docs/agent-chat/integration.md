# Embedded chat

Both applications use the same chat view. See the [workspace architecture](../architecture.md#crates)
for the crates and [decision D-22](../decisions.md) for the scope of the integration.

## Host and client

The machine that runs the agents also runs `agent-chat-host`. Package the host
beside `code-code` and update it on each remote machine. The engine can start a local
bridge or provide a stream from the remote plugin. See [the engine link](../../crates/core/src/chat.rs)
and [the chat client](../../crates/chat/src/link.rs).

The host runs the agent adapters on Tokio. The UI also keeps a Tokio runtime alive
for client I/O. GPUI applies the resulting events on its main thread.

The root [Cargo.toml](../../Cargo.toml) pins the shared Agentloft crates and patches
`workspace-hack` and `loft-protocol`. Keep these patches at the workspace root so
the host, adapters and clients share the same protocol.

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

## Embedding the view

1. Initialize GPUI Kit, the application's theme, `keymap::apply_embedded` and
   `windows::init` once. The shortcuts use the `AgentChat` and `Composer > Input`
   contexts. The phone also sets `Layout::Phone`. See [desktop initialization](../../crates/gui/src/lib.rs)
   and [phone initialization](../../mobile/rust/src/phone.rs).
2. Include the chat icons in the application's asset source. See the
   [desktop assets](../../crates/gui/src/ui/icons.rs) and [phone assets](../../mobile/rust/src/assets.rs).
   The chat reads the application theme through `Palette::of`.
3. Give `AppStore::new` the runtime, connection, `ChatDefaults` (folder and fallback
   agent) and `ChatScope`. Construct `ChatView` from the store and call `windows::embed`
   to route file and image links. See [desktop panels](../../crates/gui/src/shell/chats/agent_chat.rs)
   and [phone projects](../../mobile/rust/src/phone/project.rs).

[AppStore](../../crates/agent-chat/chat-ui/src/store.rs) owns the connection, selection
and subscriptions. [Workspace events](../../crates/agent-chat/chat-ui/src/store/workspace_events.rs)
update the shared list. Each [ThreadState](../../crates/agent-chat/chat-ui/src/store/timeline.rs)
owns one conversation's items, display rows, scroll state and rendered documents.

## Rules for the copied code

- **Most of `chat-ui` and `core` is copied from Agentloft, not written here.** Each file's first line says from which file and whether it was changed. Those marked `unchanged` are byte-identical to upstream (check with `tail -n +2 <file> | cmp - upstream/agentloft/<path>`).
- Don't restyle copied files to code-code's rules (braces, comments, formatting), and don't run `cargo fmt` with another configuration over them. A copy kept as it is can be taken again when Agentloft changes. New code written around it follows code-code's `CLAUDE.md`.
- Modules marked `#[allow(dead_code)]` in `lib.rs` are copies that still hold what only Agentloft's full app uses. That is on purpose (D-07): don't prune them.
- To take more of Agentloft, copy from `upstream/agentloft` (clone it there at the rev in `Cargo.toml`) and say what changed in the header line. [The Agentloft map](agentloft-map.md) lists the parts we use.

## Licensing

Keep attribution headers when moving copied code. See the [license](../../LICENSE),
[third-party notices](../../THIRD_PARTY_NOTICES.md) and [licensing notes](licensing.md).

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
which threads a project's chat lists, by the project's exact path, older unbound threads by folder.

The store's `ChatScope` distinguishes a project, a machine's Lead and a machine-wide
observer (`Standalone`). The application sets `CreationState` to indicate whether it is
still loading, ready, waiting for user choices or unable to create a thread. Each press
of **+** creates a `NewThreadRequest` whose ID survives retries. When the project asks,
`StoreEvent::ConfigureThread` hands the request to the embedder, which asks where the thread
works and has the project's machine set it up (code-code's dialog, the phone's screen), then
gives the store the binding (`AppStore::start_configured`). Dismissing a form calls
`cancel_configuration`. The store tracks the request in `PendingCreation` and ignores late
answers after a new gesture or a change of selection. A choice made while disconnected
waits for the next workspace snapshot in `chat-ui/src/store/workspace_events.rs`.
After a refused move the store holds the thread's messages
back until a move succeeds. `connect` has a function for each request.

## Deletion and host limits

The thread actor processes deletion in the same queue as workspace moves.
It checks the current workspace before stopping the session. A thread with its own
worktree stays open, and its agent keeps running. For a permitted deletion, the host
records the deletion before removing uploads and any private chat folder.

The embedded host does not implement `ForkThread`, turn reverts or worktree cleanup. The one fork
it makes is the thread `/btw` asks its questions in (`OpenAside`, `asides.rs`), which works where
its parent does.
Some controls in the copied view still issue these requests. The Agentloft browser,
dictation and Prompt Library are outside the embedded chat.

## Testing

Run `cargo test --locked --workspace` for the host, client and GPUI tests.
Run `cargo test --locked -p code-code-mobile --features preview --lib` for
the phone's scripted machine. The fixtures use a scratch home for the host.
Keep test data separate from `$AGENT_CHAT_HOME` (by default `~/.agent-chat`),
which holds the user's conversations and the PIDs of running agents.
