# Plan

Each phase ends with something that runs. Don't start the next phase before the previous one works.

## Phase 1: try Agentloft as it is

- Install the Linux release (`Agentloft-linux-x64.tar.gz`, then `install.sh`), or build `upstream/agentloft` (it needs Zig 0.17 for the terminal).
- Use it with Claude Code and Codex for a while: this is the chat we are taking, so we should like it first.
- Try its SSH remote too (Settings ▸ Other computers): the daemon on the other machine and the app here. That is how the chat should feel in code-code.

Done when: the user has used it and still wants its chat.

## Phase 2: the agents, without UI (done)

The agents run in a host of their own, apart from any UI, on the computer where they work; clients reach it on its socket or over SSH (D-04 to D-06):

- Agentloft's crates as they are, as git dependencies at `3a35dcf`: `loft-protocol`, `loft-view`, `loft-config`, `loft-store`, `loft-git`, `loft-harness*` and `loft-client`.
- `crates/core` (`agent-chat-core`): `loft-core`'s thread actor (`thread.rs`) and the modules it uses, copied unchanged, around a `Core` cut down to projects and threads.
- `crates/host` (`agent-chat-host`): `loftd` cut down to the socket, the connection loop and `bridge`. Its home is `~/.agent-chat` (`$AGENT_CHAT_HOME`).
- `crates/cli` (`agent-chat`): a terminal chat over `loft-client`. It starts `agent-chat-host bridge` here, or `ssh <host> agent-chat-host bridge` with `--ssh`, opens a thread (or carries one on with `--thread`), streams what the agent says, and answers approvals and questions from stdin.

Checked: a turn, an approval and a thread carried on after the client left, with Agentloft's `fake` agent, here and through a stand-in `ssh`. Still to do by the user: a turn with Claude Code and with Codex, and the CLI against a real SSH host.

## Phase 3: the chat window (built, to be tried)

- `crates/connect` (`agent-chat-connect`): the CLI's way to the host (`bridge` here or through SSH) and to a new thread, shared by the CLI and the window.
- `crates/chat-ui` (`agent-chat-ui`), on gpui-kit 0.13: `items.rs`, `ask.rs`, `theme.rs`, `themes.rs`, `spinner.rs`, `shell_highlight.rs`, `file_icons.rs`, `thread_ref.rs`, `press.rs`, `attachments.rs`, `image_preview.rs`, `file_links.rs` and the assets, copied. `store.rs`, `host.rs`, `keymap.rs`, `brand.rs` and `windows.rs` copied and cut down to one thread from the host. `chat.rs` is `render_thread` and the composer cut out of `workspace.rs` (attachments, pastes, completion, model picker, context ring, turn map); `chat/compose.rs` and `chat/find.rs` are `workspace/compose.rs` (recall, the suggestion, threads as context) and `workspace/find.rs`. `recall.rs`, `completion.rs` and `info_cards.rs` are copied whole, `model_picker.rs` without the compact-when-idle switch. `workspace.rs`, `view.rs` and `panel/agent.rs` hold the few functions of those files the rest calls.
- The host also answers what the composer asks: the agents' models (`ListModels`), commands (`ListCommands`), whether each is installed (`ProbeHarness`), files for `@` (`FindFiles`, `workbench.rs`), which paths in a reply are files (`FilesExist`, `remote.rs`), and `RetryTurn`; all copied from `loft-core`.
- `crates/app` (`agent-chat-app`): one window, one thread, with the CLI's options.

Checked: `cargo clippy --all-targets` is clean and every test passes (the 45 copied with the UI among them). On this machine, which has no display, the app connected to a host with the `fake` agent and made its thread. Nobody has seen the window yet.

Not in the window yet: dictation, agents' views (`show_ui`, they need Agentloft's browser), the Prompt Library and those of the app's own commands that need its screens (`/board`, `/inbox`, …; the ones the chat has are in `agent_chat_model::commands`), and prices from the settings (the built-in table prices what an agent doesn't). Buttons for what the host doesn't serve (fork, revert a turn, worktree cleanup) answer with an error: fork and revert need Agentloft's checkpoints and worktrees (`forks.rs`, `worktrees.rs`).

Done when: the user can chat with Claude Code and Codex in it: streaming, tools, permissions, questions, stop.

## Phase 4: into code-code and note-note

Before starting, read [integration.md](integration.md): what breaks if missed, and how to embed the view.

- The host runs where the agents run. code-code's engine starts it (or takes in `agent-chat-core`, as a plugin like the others), so threads exist headless.
- Threads get MCP tools, like every code-code feature.
- The remote plugin sends a thread's items to the client like it sends a terminal's screen, and the client's messages back. The composer is local, so typing never waits for the network.
- The chat view goes into the GUI next to the Lead terminal.
- note-note (Qt 6, QML) speaks to the host the same way: length-prefixed JSON frames on its socket or through `bridge`. Its chat view is written in QML; nothing of GPUI goes there.

Done when: a chat with Claude Code on a remote machine types without delay.

## Risks

- **Agentloft is four weeks old**, one author, written fast. Its code may move under us: we stay on a known commit and take updates on purpose (D-04), not by following it.
- **`workspace.rs` is 10,000 lines.** Only `render_thread`, the composer and the turn map were taken.
- **Agents change their protocols.** Agentloft's harnesses follow them; we take that by moving the commit (D-04).
- **code-code's engine runs on smol**, the harnesses on tokio (ADR-0010). The host is a process of its own, so the two never meet; taking `agent-chat-core` into the engine would need a tokio runtime beside smol.
