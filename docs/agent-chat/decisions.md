# Decisions

## D-01: take the chat from Agentloft (2026-12-13)

**Decision.** Copy the chat from [Agentloft](https://github.com/agentloft/agentloft) and adapt it to code-code.

**Why.**
- Apache-2.0: the code can be copied, changed and shipped in code-code (also Apache-2.0). No rewrite needed.
- Same UI stack: GPUI through gpui-kit, the crate code-code uses.
- Its agent drivers are separate from its UI (`loft-harness*`, about 17,500 lines with the protocol), so they can be taken without the app.
- Its design matches code-code's: agents run in a headless process, possibly over SSH, and the UI only receives events.

**Set aside.**
- Porting Zed's agent panel: tried, too entangled with the rest of Zed, and GPL.
- Writing our own chat on stream-json: too much to maintain alone.
- agentaps (gpui-kit 0.7.3, ACP only), agentpool-rs (one author), Sheprd (chat is 4 MB and bound to its app).

## D-02: each agent through its own protocol

**Decision.** Keep Agentloft's choice: Claude Code through stream-json, Codex through `codex app-server`, the others through ACP.

**Why.** Each agent's own protocol gives everything it offers (models, permission modes, questions, usage), without waiting for an ACP adapter to support it.

## D-03: gpui-kit 0.13

**Decision.** The copied UI code moves to gpui-kit 0.13, code-code's version.

**Why.** The chat ends up inside code-code; one GPUI in the build.

## D-04: Agentloft's crates as they are (2026-12-13)

**Decision.** The crates the chat takes whole (`loft-protocol`, `loft-view`, `loft-config`, `loft-store`, `loft-git`, `loft-harness*` but `loft-harness-acp` (D-08), `loft-client`) are git dependencies at a fixed commit (`Cargo.toml`), never copied. Files that must be copied stay byte for byte as in Agentloft, with one line on top saying where they come from.

**Why.** An update is then a new `rev`, and a diff of the few copied files against the same files upstream. Every change of ours to their code would be merged again by hand at each update.

**Cost.** `loft-protocol` keeps the types of the app's other features (pages, devices, automations…). They cost nothing at run time.

## D-05: a core of our own around Agentloft's thread actor

**Decision.** `crates/core` copies `loft-core/src/thread.rs` and the modules it uses (`handoff`, `titles`, `suggestions`, `limits`, `item_pages`) unchanged, but for two changes in `thread.rs` (code-code's D-30): each thread's MCP servers are told its thread (`CoreOptions::mcp_servers_for`), and the checkpoints are code-code's (`checkpoints.rs`). Its `lib.rs` keeps the methods of Agentloft's `Core` that those call, copied, and serves only the requests about projects and threads (and, since phase 3, what the composer asks: models, commands, agents installed, files). `pull_requests.rs` and `cleanup.rs` keep only the functions `thread.rs` calls: the chat makes no worktrees or branches, so they do nothing.

**Why.** `loft-core` is 62,000 lines and depends on the browser, devices, voice and the rest: it can't be taken whole. Its thread actor (3,000 lines) is where events from the agents become the thread's items, and is the part most worth keeping identical.

## D-06: the agents in a host, the UI a client

**Decision.** The agents run in `agent-chat-host`, a cut-down `agentloftd`, on the computer where they work. Clients speak Agentloft's protocol to it, on its socket or through `agent-chat-host bridge` over SSH (as `agentloftd bridge`). Its home is `~/.agent-chat`, never Agentloft's own.

**Why.** The UI and the agents must be able to run on different computers (code-code's remote). Agentloft already splits them this way, so `loft-client` and its thread model work unchanged, threads go on when a client leaves, and a client may reconnect from anywhere. Any UI that speaks the protocol can be a client: GPUI in code-code, QML in note-note.

## D-07: the window's UI copied from `loft-ui`, cut at the edges (2026-12-13)

**Decision.** `crates/chat-ui` copies `loft-ui`'s chat files. Those the rows use as they are stay unchanged. `store.rs`, `host.rs`, `keymap.rs`, `brand.rs`, `windows.rs` and `items.rs` are copied and cut: what they do for panes, the sidebar, terminals, the browser, devices, report cards and agents' views is taken out, and the connection goes through `agent-chat-connect`. Files the rows reach into for a function or two (`workspace.rs`, `view.rs`, `model_picker.rs`, `info_cards.rs`, `panel/agent.rs`) are copied with only those functions, at the same paths, so the rows don't change. Copied modules keep the parts only Agentloft's app uses (`#[allow(dead_code)]` on their `mod` lines) instead of losing them.

**Why.** The rows (`items.rs`, 3,800 lines, and `ask.rs`) are what makes the chat look as it does; keeping them nearly identical keeps updates a diff. They compiled on gpui-kit 0.13 as they were.

**Cost.** Agentloft's crates name a `workspace-hack` crate (cargo-hakari) that pins gpui 0.9; the workspace patches it with an empty one (`crates/workspace-hack`), or two GPUIs would be in the build.

## D-08: the ACP harness copied, so a thread's model is applied or its turn fails (2026-12-15)

**Decision.** `crates/harness-acp` copies `loft-harness-acp` and changes `translate.rs`. The thread's model is asked for even when the agent advertises no model selector (GitHub Copilot CLI advertises none on a plan with one model, nor always on `session/load`, yet takes `session/set_config_option` for `model`). A switch counts only once the agent answers it, and is then told to the core with a second `SessionReady`, which is where the core reads the model a session runs. A model the agent doesn't offer, or refuses, fails the turns that wait for it. Copilot's own error messages (no `messageId`, `Error:`, a prompt with no usage) fail the turn instead of showing as its answer. A turn's cost is told only when the agent told it. The model picker asks for the picked model by its id, the default one too.

**Why.** With Copilot the chat showed one model and another ran: Agentloft's harness sent the prompt on the agent's current model when the switch was missing, refused or still in flight, and the turn's footer kept the model the session started on. Quota errors showed as a finished turn costing $0.000. None of this can be fixed from outside the harness, and `HarnessEvent` (in `loft-harness`, shared with the Claude and Codex harnesses) stays as it is.

**Cost.** An update of Agentloft needs a diff of `translate.rs` against upstream, as `thread.rs` does (D-05).

## D-09: the protocol copied, so a long thread's outline carries its work (2026-12-16)

**Decision.** `crates/agent-chat/protocol` copies `loft-protocol` and takes its place for Agentloft's crates too (a `[patch]` in the root `Cargo.toml`, at Agentloft's version so it applies). `TurnOutline` gains `work`: what a turn the first page leaves out did besides talking, its subagents' calls and its calls of code-code's `publish_artifact` (`work.rs`, which says what counts, for the host and the chat alike). The host's `item_pages.rs` fills it, and the chat's Artifacts button and subagent view read it beside the items loaded. A subagent's own publishes still come with its steps.

**Why.** A thread over 1,500 items comes as its last turns and an outline of the earlier ones (D-05), so the Artifacts button missed the subagents and artifacts of those turns, and showed nothing at all when only they had any. Loading every earlier page to find them would cost a long thread's whole history; the outline carries only the few items the button lists. The field is optional on the wire, so a client or host without it still works with one that has it.

**Cost.** An update of Agentloft needs a diff of `model.rs` and `lib.rs` against upstream, and a new version in the copy's `Cargo.toml`. D-04 no longer holds for `loft-protocol`.

## D-10: Codex reviews eligible requests in Auto (2026-12-18)

**Decision.** Copy Agentloft's `loft-harness-codex` at `3a35dcf` into
`crates/agent-chat/harness-codex`. Set `approvalsReviewer` on thread start,
resume, fork and turn start for explicit modes. Auto uses `auto_review`.
The other modes use `user` and keep their existing sandbox and approval policy.

**Why.** The upstream adapter gives Auto and Accept Edits the same policy.
Codex can also retain a previous reviewer across process restarts. On resume
or fork in Default, read the configured reviewer for the working directory
and fall back to manual review if unavailable. When updating Agentloft,
check whether its adapter handles these transitions before dropping the copy.

## D-11: each turn keeps the effort its agent says (2026-12-28)

**Decision.** When a turn starts, the host asks its agent what the session runs with (`AgentInfoKind::Session`) and keeps the effort in the turn, for the footer under the answer. Each agent is asked in its own protocol: Claude Code with the control request `get_settings`, of which only the applied model and effort leave the harness, the rest being the user's settings; Codex says it when the thread starts, and keeps what `turn/start` sent since; ACP agents have it as their `thought_level` option. An agent that doesn't say leaves the turn without one. For this `crates/agent-chat/harness-claude` copies `loft-harness-claude` at `2413b70` and changes `translate.rs`.

**Why.** With the effort on Auto the thread names none, so the footer could only say "Auto", which is not what ran. Reading it from Claude's session files would depend on a format nobody promises, and `HarnessEvent` has no place for it.

**Cost.** An update of Agentloft needs a diff of the copied `translate.rs` against upstream. D-04 no longer holds for `loft-harness-claude`. The effort is the one at the start of the turn: a change while it runs shows on the next.

## D-12: the plan's limits and their early resets (2026-12-28)

**Decision.** The host answers `Request::PlanLimits`, which Agentloft's protocol had, from each harness's own report, asked without a session and kept for a minute. `Request::ResetLimits` is new: it uses one of the early resets an account has earned, which only Codex offers, through its app server's `account/rateLimitResetCredit/consume`. `Harness` (in `loft-harness`) has no place for that, so the host gives the core a function per agent (`CoreOptions::limit_resets`). The client names each attempt with a key, so one sent again uses no second reset. `agent-chat-model` reads the reports (`limits.rs`, `reports.rs`), for the desktop, the phone and the terminal alike.

**Why.** Claude Code tells of its account's limits but not of its early resets or offers. They could only be had by calling claude.ai with the user's sign-in, an interface nobody promises, so the panel links to the page instead.

**Cost.** An update of Agentloft needs a diff of `harness-codex/src/lib.rs` too, whose probe of the limits now shares its app server's conversation with the reset (`ask_app_server`).

## D-13: what was taken of Agentloft 0.0.12 to 0.0.16 (2026-12-28)

**Decision.** The crates used as they are move to `41ec1d3f`. Into the copied files go only: keeping the reader's place while replies arrive (`20186eb8`), tool outputs cut to 16 KB for clients (`820d8f6e`), better suggested messages, Claude Code's own first (`d7a58843`, `d8046014`, `3b67acf8`), files attached by path on the same computer (`b4454954`) and Codex's questions asked without stopping as cards (`3f5012ba`). Left out: secrets, the app's updates, the web client and its limits on which files it reads, and the settings pages.

The core keeps the questions an agent didn't stop for (`ThreadActor::questions`), where Agentloft's Codex harness does. The answer is sent as a message, into the running turn or as the next one. This replaces `Thread::async_question`, which only showed that there was a question.

**Why.** Kept by the harness, a question is lost with its session: when the host restarts, or the agent ends for being idle. Kept by the core, it is answered all the same. It still expires when the agent says something after it, so an agent that went on leaves no thread waiting.

**Cost.** An update of Agentloft needs a look at what it changes about questions in `thread.rs` and `harness-codex/src/translate.rs`. `loft-store` now rewrites Windows folders without `\\?\`, so the core makes paths canonical with `loft_config::canonicalize`.

## D-14: what was taken of Agentloft 0.0.17 to 0.0.19 (2026-12-31)

**Decision.** The crates used as they are move to `c4d5fd5e`, and the copied protocol takes its version, 0.0.19. Into the copied files goes only what the thread waits on in one line, also when that is a whole script (`4e96d7c`). The host asks `loft_client::local::check_peer` who connects, which says why it refuses and lets an administrator's SSH session on Windows reach it (`341785a`). Left out: other computers' threads in one window, which code-code has its own way for, the built-in browser, dictation, and the computer's name in `UiFiles`, which only Agentloft's settings show.

**Why.** An update of `loft-client` alone would leave the copied protocol unused: Cargo puts a patch only in the place of the version it is.

**Cost.** `loft-store` keeps `rusqlite` at 0.41, and only one crate of a build may link SQLite, so code-code stays at that version until Agentloft moves.

## D-15: background tasks are listed and can be stopped, Codex's too (2026-12-31)

**Decision.** A thread keeps what its agent left running as `Thread::background_tasks` (what it is, since when, the call that started it, whether it can be stopped), and `Request::StopBackgroundTask` stops one. For this `crates/agent-chat/harness` copies `loft-harness` at `c4d5fd5e`: `HarnessEvent::BackgroundTasks` carries a `BackgroundTask` for each instead of its name, and `SessionCommand::StopBackgroundTask` is new. `Thread::waiting_on` stays, with only the tasks after which the agent goes on by itself: it is what makes a thread wait (`is_waiting`), and all an older host or client knows.

Codex never says a command is in the background, so its harness works it out (`Waiting` in `harness-codex/src/translate.rs`): a command that still runs when Codex takes its next step, or when the turn ends, was left running. Codex goes on telling what it prints and its end after the turn, so its item stays open until then and nothing is polled. It is stopped with `thread/backgroundTerminals/terminate`, of Codex's experimental interface. Claude Code says which tasks it waits for (`is_backgrounded`), which are left out, and stops any with `stop_task`. ACP agents can't stop one.

**Why.** The chat said "Waiting on 3 background tasks" with no way to see which or to stop one, and nothing at all of Codex's: a server Codex left running went unseen, and so did the command a stopped turn was waiting for, which Codex lets run. Checked with codex-cli 0.177.4 (`fixtures/0.177.4-background-terminals.jsonl`) and Claude Code on 2026-12-31. Codex did not start a turn when a command it had left ended, so its thread does not count as waiting.

**Cost.** An update of Agentloft needs a diff of the copied `loft-harness`. A thread with something left running can't change agents or Full Access until it ends or is stopped, which now holds for Codex too. What Claude Code's commands print is in a file on the agent's machine, which the chat does not show yet.
