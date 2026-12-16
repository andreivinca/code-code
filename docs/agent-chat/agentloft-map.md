# Map of Agentloft

Read from commit `3a35dcf` (2026-12-12), version 0.0.11. Line counts are of `.rs` files.

## How it is built

Agentloft is a daemon (`agentloftd`) and a GPUI app that talks to it:

```
agent CLI  ⇄  harness (claude / codex / acp)  →  loft-core thread actor  →  loft-protocol events
                                                                               ⇣ socket, or ssh bridge
                                                    GPUI app: loft-client model → loft-ui store → views
```

- A **harness** starts the agent and translates its own protocol into canonical `HarnessEvent`s. Claude Code goes through stream-json (ADR-0003), Codex through `codex app-server` (ADR-0004), and everything else through ACP.
- **`loft-core/src/thread.rs`** (3,065 lines) runs one actor per thread. It owns the harness session, maps the agent's ids to app ids, and coalesces streaming deltas into item snapshots.
- **`loft-client`** connects to the daemon: on the same machine, over SSH (`ssh <host> agentloftd bridge`), or from a browser. `model.rs` mirrors the daemon's projections as plain data.
- **`loft-ui`** wraps these in GPUI entities (`store.rs`) and draws them.

The same shape fits code-code: the agent runs where the engine runs, possibly on another machine, and only events travel. The composer is local, so typing never waits for the network.

## Crates

| Crate | Lines | Depends on (internal) | Take? |
|---|---|---|---|
| `loft-protocol` | 4,560 | loft-view | **Yes.** Ids, items, turns, permissions, events. Trim what only the rest of the app uses (devices, pages, workbench, automation, voice). |
| `loft-view` | 659 | none | **Yes** (protocol needs it). |
| `loft-harness` | 1,123 | protocol, view | **Yes.** The `Harness` / `SessionHandle` / `SessionCommand` / `HarnessEvent` abstraction, plus a fake harness for tests. |
| `loft-harness-claude` | 3,480 | harness, protocol, view, config | **Yes.** |
| `loft-harness-codex` | 3,681 | harness, protocol, config | **Yes.** |
| `loft-harness-acp` | 9,233 | harness, protocol, config | **Yes**, copied to `crates/agent-chat/harness-acp` and changed (D-08). |
| `loft-config` | 2,810 | none | **Only the parts the harnesses read** (agent binaries, arguments). |
| `loft-core` | 61,855 | almost everything | **Only `thread.rs`** and what it needs; the rest is the app (worktrees, browser, devices, automations…). |
| `loft-client` | 1,708 | protocol, config | **`model.rs`** (thread model). The transports (`local`, `ssh`, `web`, `native`) are replaced by code-code's own engine and remote plugin. |
| `loft-ui` | 77,906 | protocol, view, client, config, docs, browser, raster, terminal | **The chat files only**, listed below. |
| `loftd`, `loft-app`, `loft-web` | | | No: daemon and app shells. code-code has its own. |
| `loft-terminal` | 5,708 | | No: code-code has its terminal. It also needs Zig 0.17 to build Ghostty's core. |
| `loft-browser`, `loft-page-*`, `loft-sim`, `loft-raster`, `loft-docs`, `loft-voice`, `loft-llm`, `loft-store`, `loft-git` | | | No. |

## The chat in `loft-ui`

| File | Lines | What it is |
|---|---|---|
| `items.rs` | 3,827 | Timeline rows: user bubbles, assistant prose, collapsible reasoning, grouped tool activity with approval prompts, turn footers. |
| `store.rs` | 4,725 | UI state: daemon connection, mirrored workspace, one `ThreadState` per open thread. **Only `ThreadState` and `Row`** are wanted; the connection part is replaced. |
| `workspace.rs` | 10,110 | The main window: sidebar, header, timeline, floating composer. The timeline list and the composer have to be cut out of it; it is one big file. |
| `workspace/compose.rs` | 817 | Composer extras: recall with ↑, quotes, thread references. |
| `ask.rs` | 993 | Questions and plan approval (`AskUserQuestion`, `ExitPlanMode`, Codex `requestUserInput`, ACP elicitation). |
| `completion.rs` | 367 | `/` commands and `@` files in the composer. |
| `attachments.rs` | 372 | Pasted and dropped images and files. |
| `model_picker.rs` | 1,004 | Agent, model and effort picker. |
| `panel/agent.rs` | 357 | A subagent's own activity. |
| `info_cards.rs` | 1,734 | `/context`, `/usage`, `/status` cards. Later. |
| `spinner.rs`, `theme.rs`, `view.rs` | small | Helpers the rows use. |

Everything else in `loft-ui` (panels, settings, device, browser, slides, docs, automations, inbox, pull requests, voice…) is out.

`items.rs` uses `gpui_kit::component::{button, text::TextView, Icon, h_flex, v_flex}`: the same crate as code-code, at 0.9 instead of 0.13.

## Found while copying

- The harnesses, the thread actor and the client need tokio (ADR-0010); code-code's engine uses smol (see the risks in `plan.md`).
- `loft-protocol` is taken whole (D-04), app-only types included, copied to `crates/agent-chat/protocol` and changed (D-09).
- `thread.rs` reaches into `loft-core`'s `handoff`, `titles`, `suggestions`, `limits`, `item_pages`, `pull_requests` and `cleanup`, and into `loft-store` and `loft-git` (checkpoints around turns).

- `items.rs`, `ask.rs` and the helpers they use compiled on gpui-kit 0.13 without a change. What changed is `gpui_kit::open_window`, which opens the window asynchronously now (`windows.rs`).
- Agentloft's crates depend on its `workspace-hack`, which pins gpui-kit 0.9: patched out (D-07).
