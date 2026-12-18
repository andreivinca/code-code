# Thread workspace remediation

Implementation handoff for the Rust workspace at `2db5c44`. Read `CLAUDE.md` and [D-35](decisions.md#d-35-a-thread-works-in-a-workspace-of-its-project-which-the-host-records) first. Use the [original plan](thread-workspaces.md) for background and additional acceptance cases. This document takes precedence for the changes below. The Rust examples specify proposed interfaces. Keep the existing crate boundaries and conventions.

## 1. What must stay true

* A person's **+** and MCP creation on a Git project default to **Local**. At +, on the project machine, pin the commit of the original checkout on disk even when the visible thread works elsewhere. A direct MCP Local creation needs no pin. Never assume a branch called main. Local shares the working directory, including on-disk changes.
* The title bar holds **+**, active dots and Threads. The chat header holds the title and **Work in**. Choosing a new worktree creates it immediately from the pin. Choosing an existing one uses its current checkout. Until first send the same draft can move repeatedly. Preserve its ID, draft, attachments and settings. Returning to a previously created private worktree reuses it.
* After first send keep the destination fixed. Keep branch switching separate, with the shared-checkout warning and the current non-forcing Git behavior. The stricter clean-tree rule and moving a started conversation remain product questions. Retain the branch picker in Work in, the changed-file counts and the phone's Artifacts navigation.
* Preserve independent IDE use, including Claude Code without a thread, with chat hidden or host unreachable. Preserve custom agent instructions. Only a verified Lead receives the built-in delegation text.
* Keep the existing thread actor, host event store, `Thread.ide_binding`, `checkout_origin`, `ThreadWorkspace`, `ProjectPlugin`, `Session`, `WorkspaceHandle` and remote replicas. Keep SQL optional. No lifecycle work on agent completion, automatic deletion, merge or PR.

**Suggested implementation decisions.** Share one live model for two threads of the same original project intentionally using the same physical checkout. Keep independent plugin instances separate even when their paths coincide. If the mapped project is already listed separately, refuse the conflicting open in either order until an explicit linking policy exists. Retain unselected models until project close. These choices protect existing buffers and preserve the ability to share an existing worktree.

## 2. Start with the failures

Seven diagnostic probes were run against `2db5c44` with temporary Git fixtures, isolated chat storage and fake harnesses. All seven failed there, while the existing suite passed 721 tests with 103 ignored. Each became a regression test of the normal suite in the step that fixed it: the engine's in `crates/core/src/ide/thread_workspaces` and `ide/close.rs`, the MCP server's in `crates/mcp/src/handlers/mod.rs`.

| Probe | Observed at baseline | Required regression |
| --- | --- | --- |
| `review_draft_retarget` | W1 returned after selecting W2 on T | Same T resolves W2, then returns to W1 with its dirty text intact |
| `review_two_drafts_one_checkout` | Two live model IDs for the same mapped project | Assert successful attach and equal IDs under the sharing policy. Also test a separate top-level open in both orders |
| `review_chat_holding` | Parent-only path lookup returns None for W | Replace this diagnostic with an action test that runs a command and opens Changes in W. Leave parent path lookup available for external callers |
| `review_closed_owner` | A's agent gets B's status after A closes | Return a typed error before any call on B, including build and stop |
| `review_buffer_in_child` | Unqualified write and qualified read disagree | Both read the same unsaved buffer while the file on disk and B remain untouched |
| `review_copy_target` | Copy writes into original | Copy and move fail before mutation. Verify both directory listings and the source contents |
| `review_open_worktree_file` | Open reports the visible unrelated project | Select the correct owner, T and file. Check focus separately from background operations |

## 3. Ownership and module boundaries

```text
host ThreadActor + store     owns durable destination, revision, cwd, role and Git
               |
       protocol + connect    exact record, changes, observations
               |
       code-code-chat        converts Thread to engine values
               |
 desktop / MCP / server ---> Ide.resolve_workspace ---> ProjectEntry registry
               |                      |                    |
        UI reveal only          validated target     model or replica
               |
         Ide.present ---> Shell.sync ---> ChatView and WorkspaceView

phone ---> Session.thread_tool ---> server lookup ---> same engine resolver
```

Keep the call direction. `code-code-core` knows neither GPUI nor loft types. `agent-chat-ui` knows the host protocol and receives embedder actions. The phone needs no local IDE or server plugin. Keep the server-side adapter through `AgentTools`. Run filesystem checks on the owning machine. Never hold a model borrow, store lock or GPUI context across an await. Carry stable values and recheck ownership after awaiting.

| Place | Responsibility | Replace |
| --- | --- | --- |
| `crates/core/src/ide/thread_workspaces.rs` | Binding validation, lookup and public engine APIs | `known_thread` returning a model by ID and editing only its label |
| `crates/core/src/ide/thread_workspaces/registry.rs`, new child module | Live model ownership, aliases, handle enumeration | `ProjectEntry.threads: Vec<ThreadEntry>` |
| `crates/core/src/ide/{mod,window,entries,machines}.rs` | Presentation, lifetime, close, restore and remote refresh | Independent updates to active project and thread |
| `crates/chat/src/bindings.rs` | Host record conversion, shared creation and discovery | Default-only `person_thread` as the entire UI policy |
| `crates/mcp/src/handlers/target.rs` | Tool routing and validated local target | Repeated active-project fallback and shadow binding in `ToolArgs` |
| `crates/gui/src/shell/thread_selection.rs` | One desktop selection controller and commands from the chat | `follow_shown` inferring intent from arbitrary store updates |
| `crates/agent-chat/chat-ui/src/project_threads.rs` | Explicit creation context, selection intent and draft changes | Three meanings of `new_threads == None` |
| `crates/plugins/remote/src`, `crates/remote-{protocol,client}/src` | Validated attach, tool calls, transport and reconnect | Replica identity tied permanently to the first thread |
| `mobile/rust/src/{chats,tools,phone/project}.rs` | Device selection, typed target and stale-response checks | Selection by directory and implicit fallback while loading |

## 4. Engine registry

Use existing `state::ChatProject { machine, path }` for the exact original project. For a solution, path includes its filename. Derive the local key from the canonical opened path using `paths::key`. Keep server-provided remote paths in the server's spelling. Compare remote paths on the server. Keep the original in the existing `ProjectEntry.workspace` or `remote` slot. A registry belongs to exactly one ProjectEntry.

```rust
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum WorkspaceKey {
    Original,
    Checkout(PathBuf),
    Instance(String),
    Remote(String),
}

struct Assignment {
    key: WorkspaceKey,
    binding: ThreadBinding,
}

#[derive(Default)]
struct WorkspaceRegistry {
    assignments: HashMap<String, Assignment>,
    children: HashMap<WorkspaceKey, OwnWorkspace>,
}

#[derive(Clone)]
pub struct ResolvedWorkspace {
    pub owner: ChatProject,
    pub thread: Option<String>,
    pub revision: Option<u64>,
    pub handle: WorkspaceHandle,
}
```

`Checkout` uses the canonical **mapped project path** on the owning machine. `Instance` uses the thread ID. For a remote entry use the server's opaque destination key returned by resolution, scoped by machine and original project. `Original` never enters `children`. Two Local conversations can have distinct `ResolvedWorkspace.thread` and the same original handle. The registry is a cache, reconstructed from verified records. Keep no second durable binding table.

### Resolution and commit

1. Turn `thread_workspace` and `thread_handle` into thin wrappers over a common resolver. Provide an explicit original target for standalone callers. A failed thread lookup must have a different result from an explicit original request. Keep the existing local wrapper's `Model<Workspace>` return contract for MCP.
2. Locate the owner by stable identity. Validate project kind, binding state, provider and the expected owner before testing the cache. Validate revision even on a hit. For mapped projects split `open_checkout` into validation/mapping and opening. Use `ide/worktrees.rs::counterpart`, verify the canonical file and its containing directory inside W, and verify cwd. Run Git and filesystem inspection outside the UI update. The authoritative remote server performs these checks for a replica.
3. Compute the key. A change to label, branch or base metadata refreshes the record. A change to the actual destination requires another lookup. Treat a changed configuration for a live plugin instance as an explicit reconfiguration requiring provider support. Fail visibly when unsupported.
4. After background work, re-find the same open project instance and revalidate the request. Use a per-open generation on ProjectEntry so closing and reopening the same path invalidates an old result. Double-check the registry before constructing a new model. Install the prepared handle and assignment in one engine update. If loading failed, leave existing buffers alive and fail the requested resolution.
5. For W1 → W2 → Local → W1, only the assignment changes. W1 and W2 retain their respective watchers, tabs, unsaved edits and terminals. On a new request for T, reject an obsolete revision even if the old model still exists. Do not select or persist UI state from a background resolution.
6. Have `loaded_here`, `handles`, `loaded`, `unsaved_files` and `shutdown` enumerate each actual model once. Change `owner_of(WorkspaceId)` to return the owner and destination key. An arbitrary first thread ID is ambiguous for shared workspaces. Use the selected conversation or the request's captured thread when identity is needed.
7. Guard `Ide::add_project`, `switch_project_worktree` and mapped opening symmetrically against a second writer of the same canonical project. Audit `machines.rs::sync_projects_of` so an unchanged remote owner retains its registry. Never add child paths to Recent or to the saved top-level list. Retain `Session::Checkout` persistence by mapped path and `Session::Instance` by owner and thread.

Make the final installation synchronous. A suitable split for the engine is shown below. `PreparedTarget` contains only validated data, with the owner generation and destination key. Use the repository's existing background runtime for inspection.

```rust
enum WorkspaceRequest {
    Original(ChatProject),
    Bound { owner: ChatProject, binding: ThreadBinding },
}

async fn resolve_workspace(ide: &Model<Ide>, request: WorkspaceRequest) -> anyhow::Result<ResolvedWorkspace> {
    let preparing = ide.read().prepare_target(request)?;
    let prepared = preparing.await?;
    ide.update(|ide| ide.resolve_prepared(prepared))
}

impl WorkspaceRegistry {
    fn check_assignment(&self, key: &WorkspaceKey, binding: &ThreadBinding) -> anyhow::Result<()> {
        if let Some(previous) = self.assignments.get(&binding.thread) {
            let current = previous.binding.workspace_revision;
            let incoming = binding.workspace_revision;
            anyhow::ensure!(incoming >= current, "Stale workspace selection");
            anyhow::ensure!(incoming != current || key == &previous.key, "Conflicting workspace selection");
        }
        Ok(())
    }

    fn bind(&mut self, key: WorkspaceKey, binding: ThreadBinding) -> anyhow::Result<()> {
        self.check_assignment(&key, &binding)?;
        anyhow::ensure!(
            key == WorkspaceKey::Original || self.children.contains_key(&key),
            "The workspace is unavailable"
        );
        self.assignments.insert(binding.thread.clone(), Assignment { key, binding });
        Ok(())
    }
}
```

Make `Ide::prepare_target` return `anyhow::Result<LocalFuture<anyhow::Result<PreparedTarget>>>` with owned input. Run `check_assignment` before allocating a model. Construct the child only on a miss, insert it and call `bind` without yielding. Check pending and unavailable observations too. Track the highest observed revision even while no assignment can be installed so an older ready reply cannot undo a failure. The original slot must be loaded separately before binding Local. `Ide::present(&ResolvedWorkspace)` alone changes focus and selection. `resolve_prepared` must also work in headless mode. Use the same entry points from desktop, the MCP server and server attach. Avoid blocking on local futures from the engine thread.

Once revisions exist, update `review_draft_retarget` to increment the revision on each move and assert that a late W1 reply is rejected. Test returning to W1 with a **newer** revision. For older peers lacking this contract, restrict mutable destinations to operations the peer can validate. Never invent ordering from the arrival order of replies.

## 5. Host and Git

### Version a change of destination

Add a serde-defaulted `workspace_revision: u64` to the patched `loft_protocol::Thread` in `crates/agent-chat/protocol/src/model.rs`. Existing data starts at zero. Carry it through `GetThreadWorkspace`, snapshots, `ThreadUpdated`, `bindings::record_of`, `ThreadBinding` and remote targets. Keep it independent of title, streaming deltas and wall-clock timestamps. Update literals in fixtures, handoff and scripted machines. Old records with missing roles stay unclassified.

* In `crates/agent-chat/core/src/thread.rs` keep `ThreadActor::run` as the serialization point. Combine the UI's `SetThreadWorkspace` then `PrepareThreadWorkspace` and MCP's optional branch operation into one actor command for a destination choice. Pass the expected revision, requested location and optional branch. Validate before mutating. Reuse `worktrees::{prepare,reopen,existing}`. New UI choices produce a ready destination in one successful reply. Preserve the existing first-send gate for an MCP-created pending worktree.
* Build a candidate Thread from the previous value. Validate Git, update cwd, workspace, choice, provisioning and revision together. Commit the event before publishing the candidate or starting a harness. Do not modify the live actor in advance of a fallible save. A failed selection leaves the previous binding and draft intact. Show the failure and block accidental send to the previous destination until the user acknowledges or retries. A filesystem change cannot be rolled back by reverting a struct. Reinspect Git and surface a recoverable conflict after partial success. Preserve adoption checks for a crash after worktree add.
* Reject stale expected revisions and any move after a turn has started. Include the revision observed by the composer on the first send so a second device cannot redirect a pending prompt. Preserve `give_back` for unsent text and attachments. A lost reply triggers exact lookup. Never replay a send automatically. Use an explicit new request variant when an older peer could ignore a safety condition. Cover both host and client decoding and fail closed on unsupported requests.
* Allocate a UUID at the start of the creation gesture. Keep it across transport retries. `project_threads.rs::thread_made_for` currently compares only project identity. Compare immutable creation inputs, including initial choice, versioned non-secret settings and pin policy. A later draft move must leave the original retry comparison valid. Store that initial fingerprint with the creation record. Reject reuse with different inputs. No request should log raw form values.

### Validate the project, report reality

`project_threads.rs::check_project_path` currently tests the original file but `worktrees::pin` pins the containing folder. Keep the existing relative directory for cwd. Derive an additional relative project path from the verified original file or folder. Check the exact tree entry and type at the pinned OID or chosen branch before creating or switching. Validate the existing checkout too. Check canonical containment and mapped project identity after checkout. A directory containing another solution cannot satisfy a missing `.slnx`. Handle roots, linked originals, symlinks, Windows paths and a missing project after an external edit. Refuse before launch. Apply the same ready check on subsequent turns even with an existing session.

In `project_threads.rs::workspace_json` remove the unconditional `origin.branch()` fallback for Local. Keep the public keys. Add separate proposed fields if needed. Avoid running Git inside JSON formatting or holding the store lock during inspection.

| Destination | Actual branch | Pin and proposed name |
| --- | --- | --- |
| Local | Current branch of original or null if unknown | Preserve original pin for draft switching. Never report the generated branch as current |
| Pending worktree | null | Show proposed branch and pinned base separately |
| Ready owned worktree | Observed branch of W | Preserve the creation base even when W advances |
| Existing worktree | Observed branch of the chosen directory | The draft pin is not evidence that this checkout was created from it |
| Independent instance | null | Provider label and sharing description only |

Use separate original and selected Git summaries in `chat/destination.rs` and `work_in.rs`. On the phone, W's branch must not become the label for Existing local checkout. Invalidate affected summaries after a branch change and refresh MCP facts. Never poll Git for non-file providers.

### Branch changes across shared checkouts

Keep Git work on the project machine. Factor validation for thread requests out of `ThreadActor::set_branch`. Route desktop, phone and `set_chat_thread` through one project-machine service which checks unsaved documents across all loaded models of that physical checkout, then asks the host actor to switch. Use the canonical checkout root to coordinate branch changes across solutions and threads. The host can keep a shared gate for active turns and an exclusive one for switches. Acquire before starting a turn and release on every terminal and cancellation path. Return a conflict immediately if busy. Keep the guard off unrelated worktrees. Never wait for another actor while holding the store lock.

Keep ordinary unbound IDE branch operations usable without the chat host. Route `handlers/git.rs::switch_branch` and `Command::SwitchBranch` for managed targets through the same checks. Return a real error for dirty buffers in `workspace/branch.rs`. Retain Git's handling of committed and uncommitted on-disk files without force or stash. Broadcast refreshed branch information to every affected model. Record the last branch seen by the agent and compare at the next turn so another thread's switch and host restarts are covered. A host in another process cannot see unsaved GPUI buffers on its own. Use the engine preflight for UI and remote requests and recheck Git at execution time. Document the limit for independent external Git operations.

## 6. MCP routing

In `crates/mcp/src/handlers/mod.rs` replace the sequence `from_caller → machine_call → remote_call → ensure_project_takes → handler resolves again` with one route per call. Keep `ToolArgs` for user values. Carry the resolved target in a separate context. Reuse `ToolId` and `Tool::needs`, and introduce an exhaustive scope classification in `tools/mod.rs`. Compiler errors should catch a new tool with no scope.

```rust
enum Route {
    Global,
    Lead,
    Owner(ChatProject),
    Workspace(ResolvedWorkspace),
    Forward { machine: String, project: Option<PathBuf>, thread: Option<RemoteThread> },
}

struct RemoteThread {
    id: String,
    expected_revision: u64,
}

struct WorkspaceCall<'a> {
    args: &'a ToolArgs,
    target: &'a ResolvedWorkspace,
    workspace: Model<Workspace>,
}
```

`WorkspaceCall` is for local handlers only. Derive its model from the local handle once. An async operation clones the model and owned arguments before waiting. A forwarded request carries the canonical project and, for an explicitly scoped remote thread, its ID and expected revision. Resolve on that machine. Never transmit the caller's local model, trust a client-supplied cwd or serialize a local thread binding into an unrelated machine.

| Request | Route |
| --- | --- |
| Global inventory and settings | No implicit model load. Preserve the existing artifact caller defaults |
| Chat, project configuration and project lifetime | Original logical owner, exact thread where specified. Keep `@lead` distinct |
| Managed T, no selector, matching original or mapped project, or a path inside W | T's verified workspace, even if another local or remote project is visible |
| Managed T, missing owner, unavailable provider or inconsistent record | Return an error. A closed owner cannot become the active project |
| Managed T, path in original or sibling W without an explicit different project | Reject before forwarding or opening a file |
| Explicit different project or machine | Honor the intentional target, check its paths and existing capabilities. Reject ambiguity. An incoming `ThreadTool` is already scoped and must reject conflicting selectors |
| External stdio with a matching cwd, no thread | Matching original project without contacting chat |
| Lead or external HTTP without a matching cwd or selector | Active logical project's original model. Preserve no-project behavior |
| Legacy conversation or explicit folder override | Keep D-30 owner lookup and the saved elsewhere association |
| UI navigation | Resolve first, then request presentation of that exact target. Build, run, stop and background edits leave selection alone |

**Implementation order within MCP**

1. In `caller.rs` distinguish no thread, a verified legacy record and lookup failure. Initially read a fresh record per managed call through `bindings::record`. Share it inside that call. Remove the indefinite `Threads::remember` cache for mutable records. If caching is later needed, invalidate on revision change, machine disconnect and host restart. Use an injectable lookup for tests. Initialize, tools/list, get_agent_instructions and tools/call must agree on role and workspace. An unknown caller never gains Lead guidance.
2. In `handlers/target.rs` resolve explicit machine and project selectors once. For a managed caller resolve the owner before trying generic path inference. Match both the exact original path and the mapped project path that `get_status` returns. Handle nested solutions without deriving ownership from a filename or the visible project. Keep `project_for_path`'s historical fallback confined to unbound callers. Preserve `with_callers_thread` only for the existing tool defaults.
3. In `handlers/mod.rs` construct the local context from the resolved model and run feature checks against that same model. Pass it into `editing`, `files`, `symbols`, `explorer`, `refactoring`, `diagnostics`, `run`, `debugging`, `git`, `views`, `terminals` and plugin tools. Migrate each family with tests. Audit `ExportView`, which uses a workspace despite its current `acts_on_project` value. Keep exports to user-selected files an explicit operation. Preserve UI-only calls to `WindowTools` using a typed selection request.
4. In `ide/activity.rs` retain the originating `WorkspaceId` in each model event. `handlers/activity.rs::wait_for_events` captures the resolved ID once, filters by it and preserves the existing global events and sequence cursor. Include an explicit closed-target outcome. Test equal paths for two independent instances and different paths for a parent and W. A wait must never jump to another model after a selection change.
5. In `handlers/chat.rs`, `crates/chat/src/{threads,control}.rs` check an explicit thread against the requested owner or recorded elsewhere association before mutations. When only an explicit thread identifies the conversation, resolve it by ID without silently substituting the latest. Keep the existing latest behavior where the schema promises it. A folder override of a Lead retains its role.

### File operations

Centralize scoped file validation in `handlers/target.rs` with helpers for open, create, directory destination and entry mutation. Use the actual worktree root on the project machine. Keep paths in raw form until validation. `ToolArgs::path` currently normalizes before inspecting symlinks.

* For existing targets, check containment with component-aware path handling and canonicalize according to the operation. For creation, canonicalize the nearest existing parent and validate remaining components. Reject traversal, conflicting volumes and a symlink ancestor escaping W. Check the directory entry itself as well as a followed target where relevant. Preserve existing behavior for external unbound calls.
* Validate both `path` and `to_folder` before copy or move, check the final basename for rename and validate all paths before a batch edit. Include open_file, reveal, breakpoints, language-server edits and plugin file operations. A valid source cannot authorize a destination outside W. Do not blanket-rewrite arbitrary strings, shell commands or plugin settings. This is IDE routing, not filesystem sandboxing.
* The old test in `handlers/mod.rs` checked a successful write on disk. Keep that assertion and add `save=false`, qualified and unqualified reads, the document ID, visible owner and a check that B has no new tab.

## 7. Desktop selection and chat actions

Replace `AgentChat::follow_shown` and the last-value observer in `shell/agent_chat.rs` with explicit intent and acknowledgement. Retain the single ChatView per original owner and the existing TitleSwitch. Split `AppStore::select_thread` into a request path for embedded project chats and an internal application path for accepted selections. Standalone and Lead can apply directly. Host events still update the timeline, badges and drafts.

```rust
enum SelectionIntent {
    Original(ChatProject),
    Thread { owner: ChatProject, id: String },
    Restore(ChatProject),
}

struct SelectionTicket {
    generation: u64,
    owner: ChatProject,
    owner_generation: u64,
    thread: Option<String>,
    revision: Option<u64>,
}

enum Presentation {
    Ready(ResolvedWorkspace),
    Loading(SelectionTicket),
    Unavailable { request: SelectionTicket, reason: String },
}
```

Keep the ticket in `Shell`. Use an explicit selection state on the engine side so a Local thread still has a conversation ID. A workspace can belong to several conversations and `selected_thread()` alone cannot decide which handle to display.

1. **Request.** Route list, dots, keyboard, + completion, history, Projects rows, `show_chat`, `open_file` and restore through the same controller. Route selection served from headless MCP through the same engine presentation API. A UI request from MCP carries an exact owner and requested thread to the shell. Keep existing synchronous window-tool responses honest about whether an action was requested or completed.
2. **Prepare.** Increment generation before each request, including parent activation and close. Resolve the exact thread from a verified snapshot or host lookup. Reject a mismatched owner. When changing the currently selected draft's destination, suspend workspace actions immediately. A newer revision for the selected ID is a new selection request. Ignore ordinary streaming events and changes to other threads.
3. **Commit.** On completion recheck the ticket, open owner generation, connection generation and binding revision. Stale results may warm the cache. Only the current result can call `Ide::present`. Update project, conversation and handle in one engine update, notify once and apply the matching chat selection without emitting another request. Split common activation logic out of `Ide::activate` so selecting a child does not first persist and focus Original. Let `Shell::sync` mount the correct WorkspaceView before focusing.
4. **Pending and failure.** Reuse the notice layout in `workspace/thread_notice.rs`. Guard keyboard shortcuts, F5, editor, terminals, Changes and the narrow `ColumnWidth::Fill` layout too. Do not expose a writable previous model beside a new conversation. For missing W or plugin show Retry and Open original. Retry loads the existing record. No automatic recreation or resubmission.
5. **Restore.** Persist `state::ThreadSelection` by exact owner, with optional last local thread and expansion state using serde defaults. Read it on startup including when chat is hidden. Explicit parent activation shows Original with the last eligible local conversation or list. Incidental refresh, hiding chat, opening the list and reordering projects keep the selected pair. No saved child means a normal IDE open with no chat dependency. A failed restore still permits immediate access to Original.
6. **Navigation.** In `shell/projects_panel/{agents,rows,tree,mod}.rs` reuse the existing per-machine watch. Render expandable active and running child rows, deduplicate by thread ID and keep history in Threads. Keep parent keyboard numbering, drag, context menus and project count unchanged. Opening a child uses its exact owner. Parent + works even for an inactive project. Never allocate one store or engine model per visible row.

### Capture the target before deferring a chat action

Keep `thread_id` from `StoreEvent` through `agent_chat.rs::follow` and `shell/chat.rs`. Attach the owning `ChatProject`, expected revision and original event arguments. Resolve a bound action against the captured thread even if another conversation is now highlighted. Use the current ticket to decide whether to reveal a view. Cancel an obsolete user action if its target changed. Never redirect it.

```rust
fn run_in_target(target: &ResolvedWorkspace, title: String, command: String) -> Pending {
    target.handle.send(Command::RunInNewTerminal { title, command })
}
```

Consume the returned future and report failures on the originating target. For a UI action, find `views[handle.id()]` after presentation. Resolve relative file paths and turn diffs against the thread cwd using the owning machine's path rules. OpenFile, OpenTurnDiff, ShowChanges and OpenAgent must not infer the destination from `current_view()` or the first project on a machine. Keep artifacts addressed by machine and thread. Preserve Lead and legacy unbound handling.

Change `shell/projects.rs::project_of` to use `owner_of`. Key `ChatPanel.git` by live workspace ID and track the original separately. `follow_git` can update a background cache, but only the selected destination updates Artifacts. Refresh on initial attach and return to a view. Remove stale entries when the model closes.

## 8. Close safely

Implement a shared close operation in `crates/core/src/ide/close.rs`. Use it from `shell/projects.rs`, `shell/close_guard.rs`, `Ide::close_local_project` and the remote server. Remove the single-handle closure in `Shell::handle_of`. Count unique dirty documents across unique handles. Keep equal paths in different plugin instances distinct.

```rust
struct DirtyDocument {
    workspace: WorkspaceId,
    document: DocumentId,
    version: u64,
}

struct CloseReview {
    owner: ChatProject,
    owner_generation: u64,
    dirty: Vec<DirtyDocument>,
}
```

Use the editor's actual document version type and existing `Unsaved::Discard` semantics. Capture an immutable review before the dialog. Present the total and workspace labels. At confirmation re-resolve by owner and compare the versioned set. New or modified dirty documents require another review. Cancel releases nothing. Save All sends `Command::SaveAll` to each reviewed handle, awaits all replies, reports failures and closes only if the final check is clean. Discard must cover precisely the acknowledged changes. Recheck and detach in one engine update. A prompt answered after close and reopen cannot close the replacement project.

For remote close the server sees children opened by other clients. Add a preview request returning the summary and an opaque review ID bound to that connection and open project. Apply save or discard against the retained server review. Reject stale or lost reviews and repeat preview. Keep existing unqualified remote close safe by refusing unsaved changes without a review from the interactive flow. Preserve explicit MCP discard semantics with a resolved owner and a fresh review for that call. Window quit must still cover every loaded local model. Disconnecting a replica is separate from closing a project on its server.

## 9. Shared creation, ownership and plugin choices

`new_threads: Option<NewThreads>` currently collapses standalone chat, a Lead and a project awaiting discovery into the same state. Initialize the context **before** showing the first enabled +. Keep the owner available independently of whether a new thread can be created.

```rust
enum ChatScope {
    Standalone,
    Lead,
    Project { project_path: String, kind: String },
}

enum CreationState {
    Loading,
    Ready,
    Refused(String),
}
```

Bind scope to each AppStore at construction. The store already knows its folder and connection. Preserve a standalone constructor for non-embedded clients. `ChatOf::Lead` and `ProjectScreen::lead` must explicitly pass Lead. Desktop project and phone project pass the exact project file or folder and kind. Route all creation actions, including `/new`, keyboard, list and title bar, through the same command.

| Context | Creation on host |
| --- | --- |
| Standalone or legacy unbound folder | Existing `start_thread` |
| Lead, including a Lead folder override | `start_lead_thread` and `CreateLeadThread`. Preserve the elsewhere association |
| Project with discovery in progress | Disable or retain one pending gesture with its UUID. Never send the standalone request |
| Discovery failed or peer unsupported | Show reason and retry. Existing history and standalone IDE stay usable |
| Eligible Git + | `start_worktree_thread` with the Local binding and pin enabled |
| MCP or provider choice | Validate the actual requested choice, then `start_bound_thread`. Explicit mapped checkout pins on creation |
| Explicit project folder override | Preserve D-30 unbound behavior. Never silently replace a bound draft with another conversation |

### Filter before displaying, restoring or mutating

Put the shared membership predicate on protocol data, for example `Thread::belongs_to_project`. Use it in `agent-chat/core/src/project_threads.rs` before the existing 200-row cap and in `AppStore::lists`, active dots, `projects_panel/agents.rs` and `mobile/rust/src/phone/home/agents.rs`. A bound record requires exact owner and kind when known. A verified Lead belongs only in its Lead scope. Recognize historical unbound records by folder and saved elsewhere links. Folder alone cannot promote a legacy agent to Lead. Keep directory-wide legacy history readable for two solutions in one folder.

Update `core/src/state.rs`, `ide/active_chat_threads.rs`, `shell/chat_active.rs`, `agent_chat.rs::remember_shown` and `mobile/rust/src/chats.rs`. Persist selected and active IDs by machine, scope and exact owner. Load the old directory-keyed data as a migration input and validate each ID before use. Preserve unread status and ordering. Never overwrite another owner's list with a filtered subset. Resolve exact IDs outside the first page.

For changed-file counts use the same filtered list as the rendered rows. In `chat/threads.rs` gate polling on actual visibility, connection, screen and a single outstanding request. Scope replies by owner, revision and list generation. In `project_threads.rs::count_thread_changes` exclude non-file providers and pending destinations, group by physical Git checkout root, and fan the result out to all its threads. Zero and unavailable must remain distinct. A shared checkout count describes the checkout's changes, without attributing them to a particular agent.

### Make plugin choices usable from all three clients

Keep the existing `ThreadChoices`, `ThreadChoice`, `Form`, `FormValues`, `ConfiguredThread`, `Requester` and `Provisioning` contracts in core. Split `bindings::person_thread` into discovery and configuration. Use the same functions on the hosting machine for desktop, remote and MCP.

1. Return the complete validated choices and default IDs for an exact owner. On + recheck availability. For ordinary Git projects keep one-click Local plus the existing specialized Work in picker. For other providers show a chooser when several options exist or a form is required. A single option without fields can start immediately. Display the plugin's label and sharing description even when there is no Git branch.
2. Keep the presentation in the embedding application. Emit a typed creation request from `agent-chat-ui` with request ID, harness and owner. Reuse `shell/form_dialog.rs` and `shell/creation.rs` on desktop and extract the field controls of `phone/create.rs` for mobile. Have the embedder return a prepared binding to the store only after successful configuration. Cancel creates no thread. Keep the UUID through retries. Avoid introducing a core dependency in the shared chat UI.
3. Re-read choices, validate the ID, required fields and availability and call `Plugins::configure_thread` on the owning machine. Serialize only the versioned non-secret settings reference and label into `IdeBinding`. Keep credentials and raw form values out of events, logs, status and persisted UI state. Keep connector-specific code inside the plugin. `Plugins::open_thread` restores independent instances. A missing provider reports an unavailable target.
4. For remote discovery and configuration add typed requests using existing core descriptor and form types. Route from `RemoteWorkspace` and `remote-client::Session` through `server/session.rs` to the project machine. Return a common serializable prepared choice in core terms. Convert at the chat boundary. Remove the duplicated private `PersonThread` schema in `mobile/rust/src/tools.rs` after migrating clients. Keep the old `NewThread` exchange only for compatible older default choices.
5. Exercise the existing `plugin/fixture.rs` provider through UI, MCP and a remote client without that provider installed. Choose its non-default sandbox, reject a missing field, submit valid values, reopen after restart and cancel a query or action in only one instance. Test an empty registry and disabled SQL. The common UI and protocol should contain no provider name checks.

## 10. Remote and phone

Keep code-code remote and agent-chat host protocol negotiation separate. Remote protocol 2 introduced `AttachThread`, `ThreadTool` and `NewThread`. Group the new versioned operations under one capability or a new remote protocol generation. Update `remote-protocol/src/lib.rs`, `remote-client/src/session.rs`, `plugins/remote/src/{host,workspace,replica,server/session}.rs`, all trait implementations and the scripted machine together. Preserve old message layouts for existing clients. An old peer can still serve supported ordinary operations. A feature requiring validated targeting must show an update error before sending an unsupported mutation.

```text
client selects T at revision r
    -> attach(owner, T, expected r, request sequence)
    -> server reads host record and verifies owner, revision and state
    -> engine resolves without presenting
    <- attached(server workspace ID, destination identity, revision)
    -> client validates connection and request sequence before enabling input

phone action on T
    -> thread tool(owner, T, expected r, tool, args)
    -> same validation and local workspace dispatch
    <- result applied only to the matching page and generation
```

* Avoid replacing `Host.workspaces[server_id]` with a second independent copy. Use one replica per physical destination per connection. Keep thread references outside the replica. If two attaches converge on the same ID, share one subscription and detach only after the last reference. A stale completion must never detach a subscription used by a newer request. Check the existing server `attached` map and `Host::on_attached` together.
* Separate the logical thread target from the live editor attachment. Pin editor commands to the already displayed server workspace ID and connection generation. Freeze input while a move is pending. Reconnect by exact owner and thread, verify revision again and replace transient IDs. An old retained W1 with no remaining assignment must never reconnect as W2 through a reused thread ID. Retain the server's model and dirty state, with a way to return to W1 through a valid association. Preserve project-wide save and close visibility for retained models.
* For mobile replace `Option<WorkingThread>` as the entire routing state with explicit `Loading`, `Original`, `Bound` and `Unavailable`. A missing snapshot during restore is Loading. Only a verified legacy or explicit original target uses the ordinary route. Include owner, machine, thread and revision in the cache key for Explorer, Search, Changes, Run, file screens and terminals. Clear Git badges when changing target. In `ProjectScreen::count` capture the key before await and compare it on completion, including A → B → A via a generation counter.
* Bind reviewed revert versions to the selected target. Reject a stale confirmation when another device moved the draft. Preserve Back, the Artifacts menu and the round chat button. Use the exact owner for restore on reconnect. Never auto-replay input, first send, revert, branch switch, stop or build. Test client A viewing W1 while client B edits W2 and the server keeps its own focus.
* In `mobile/rust/src/scripted/machine.rs` implement the same request and error paths in the fixture. Add a real tap-through test of +, selection of an existing checkout, return to Local, first send through a fake harness and refusal of a later move. A test that preloads a completed thread covers only restoration.

## 11. Delivery checkpoints

Keep every change compiling with its consumers. Land the primitives and their tests before replacing UI entry points. Treat each row as a reviewable unit. If signature changes cross several crates, migrate their implementations and fakes in the same unit. Record the checks and remaining failures in the handoff.

| Step | Change | Exit evidence |
| --- | --- | --- |
| 0 | Run the probes, preserve the baseline and extract fixtures | Document all seven outcomes and the baseline suite |
| 1 | Host revision, exact project validation, creation retry identity and atomic destination changes | Real Git fixtures with missing solution, original branch moving, W1 → W2, stale first send, crash recovery and restart |
| 2 | Engine registry and close API | Retarget, shared model, distinct plugin instances, dirty W1 retained, two-way conflict with a listed checkout, cancel and stale discard |
| 3 | MCP scope, paths, activity and roles | Four MCP probes pass, waits stay scoped, plain stdio and HTTP still run without the chat host |
| 4 | Common creation scope, owner filtering, provider configuration and branch preflight | Two solutions in one folder, Lead only guidance, plugin fixture, conflicting shared switch and no secret in snapshots |
| 5 | Server and client protocol, replica identity and reviewed remote close | Two clients, same and different checkouts, delayed attach, disconnect, old peer and unseen dirty child |
| 6 | Desktop controller, actions, close dialog, rows and restore | Replace the path probe with actual action assertions. Verify display, terminal cwd, changes, F5, hidden restart and stale responses |
| 7 | Phone routing, provider UI and scripted tests | Real + through scripted client, late badge, reconnect, branch and revert, independent desktop focus |
| 8 | Full checks and documentation | Update D-35 by follow-up, user guide, architecture, development, MCP, mobile and agent-chat integration docs. Preserve confirmed product choices |

### Acceptance scenarios that cross modules

1. Open project A and project B. In A create T from original develop at commit X while viewing a sibling. Move the original to release. Choose a new worktree and verify HEAD X. Make an unsaved edit and start a terminal. Move T to an existing checkout, Local, then its private checkout. Verify content, branches, process and Git counts at each step. After sending, confirm the harness cwd and round-trip MCP read and edit.
2. Trigger a delayed attach, close and reopen the same project, then complete the old attach. Verify both visible panes and all action targets. Repeat with fast A → B → A, a deleted checkout and a missing provider. Verify retry and explicit return to Original.
3. Keep unsaved documents in original and two children, including equal filenames. Cancel, save, change another document while the prompt is open and attempt discard with the stale answer. Repeat from a remote client that has attached only the original. Check disk and live buffers.
4. With no host and no chat, use external stdio from A while B is visible. Initialize, list tools, open a file by line, build, run, read output and stop. Repeat HTTP with A specified and with a visible worktree of A. Assert no conversation, checkout or host lookup was created. Verify Lead, project and external guidance separately with the same cwd.
5. Open two files representing solutions in the same folder and two machines with identical paths. Check the list, dots, unread state, counts and restore. Test more than 200 records. Repeat with a plugin instance lacking file capability. Verify zero Git operations for that instance.

### Suggested commands

```sh
cargo metadata --locked --no-deps --format-version 1
cargo test --locked -p loft-protocol -p agent-chat-core -p agent-chat-connect -p agent-chat-host
cargo test --locked -p code-code-core -p code-code-chat -p code-code-mcp -p code-code-sql-plugin
cargo test --locked -p code-code-remote-protocol -p code-code-remote -p code-code-remote-client
cargo test --locked -p agent-chat-ui -p code-code-gui -p code-code-mobile
cargo test --locked -p code-code-mobile --features preview --lib
cargo check --locked -p code-code --no-default-features
cargo tree --locked -p code-code --no-default-features -e normal
cargo clippy --locked --workspace --all-targets
cargo test --locked --workspace -j 3 --no-fail-fast
git diff --check
```

Verify that the normal dependency tree excludes `code-code-sql-plugin` in the optional build. Run repository lint checks and record interactive desktop, Android, iOS and SSH checks separately. A scripted test is evidence for its scripted environment only. Report skipped checks and remaining product decisions. Keep changes scoped to the feature.
