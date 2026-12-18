# Thread workspaces implementation plan

> **Historical design at `114778e`.** For work on the implementation at `2db5c44` and later, start with the [remediation plan](thread-workspaces-remediation.md) and D-35 in [decisions.md](decisions.md). They supersede the original defaults, header layout, worktree timing and branch controls below. Use the remaining acceptance cases as regression coverage.

## Start here

Read `CLAUDE.md` and this document before editing. The product behavior in sections 1–8 applies together. Section 9 gives the build order and acceptance checks. Use the existing architecture and repository conventions. Suggested Rust type and method names may change. Keep the externally visible behavior and caller defaults stable.

* Begin with step 0. Check the baseline with `cargo metadata --locked --no-deps --format-version 1` and targeted tests for the crates about to change. Record pre-existing failures separately. For step 0 verify the provider contract at registry level. Exercise end-to-end routing with that fixture as the later layers land.
* In steps 1–2 add the common binding and caller role before enabling new creation paths. In step 3 test independent plugin instances and Git workspaces with the same resolver. In step 4 verify external clients with no host. Implement the shared chat creation and selection API before the phone and desktop consumers in steps 5–6. Keep existing clients usable throughout.
* Check each step with targeted tests, then run the full matrix in step 7. At each handoff record the last completed step, files changed, checks run, failures or skipped platforms and next concrete task. If the context resets, inspect the working tree and this checklist before continuing.
* Exclude automatic post-agent actions, integration and cleanup decisions. Preserve the existing standalone IDE and external Claude Code workflow throughout. Never use a user's project or live server as a destructive test fixture.

## 1. Product contract

A project stays in Projects once. Selecting a thread selects its conversation and the IDE that works on the same files. Switching away leaves the agent, editor buffers, terminals and running processes alive. For file projects the right-hand Changes panel watches the selected checkout. Other projects supply their views through the [plugin contract](#plugin-contract).

**Every new Git worktree created via + starts from the branch checked out in the original project on disk at the time the machine handles +.** Sample its exact commit then. A thread in focus, the default branch, the remote tracking branch and a cached branch label are all irrelevant to this choice. The original project means the path opened as this project, even when that path is itself a linked worktree. Leave the original working directory, index and branch untouched.

Example with a solution at `/src/shop/backend/Shop.slnx`

| Action | Chat | IDE | Base of new work |
| --- | --- | --- | --- |
| Open Shop, currently on develop at A | Local history | Original solution | — |
| Press + and type a draft T1 | T1 | Preparing view with an Open IDE action | develop at A |
| Original changes to release at B before send | T1 | Same draft | Still develop at A |
| Send T1 | T1 | T1 checkout of backend/Shop.slnx | A |
| Press + while T1 is running, then send T2 | T2 | T2 checkout of backend/Shop.slnx | release at B |
| Edit T2 without saving, switch to T1 | T1 | Existing T1 buffers, Changes and processes | — |
| Return to T2 | T2 | Unsaved edit still present | — |
| Select Shop | Local history | Original solution on release | — |

For a new Git thread, the title bar shows the proposed worktree name. Selecting the name lets the user work directly in the original checkout instead. See [New thread destination](#new-thread-destination).

### Lead and external agent defaults

**Lead and external MCP agents default to Local for Git projects.** Local means the branch currently checked out in the original project on its own machine, including on-disk changes. Keep the current branch even when its name differs from the repository default. Do not create a worktree or switch branches implicitly.

| Entry point | Default for an eligible Git project |
| --- | --- |
| User presses + in the project UI | New worktree, with Local available in the selector |
| Lead or external client creates a project thread via MCP | Local, even when the visible thread has a worktree |
| Lead or external client runs a workspace tool without an explicit checkout | Original checkout of the resolved project |
| Agent already assigned to a project thread | Its bound workspace, including an explicitly chosen worktree |
| Follow-up to an existing thread | Keep that thread's binding |

This rule applies to project work delegated by the Lead. The Lead's own chat remains outside all projects. Providers without checkout support use their own defaults.

### Standalone IDE and external clients

**Opening a project must provide a complete, usable original IDE even if the user never creates a chat thread.** Claude Code running in a separate terminal is the reference workflow. Apply this to any external client. No client-name checks, mandatory thread IDs, new MCP settings or automatic delegation.

* Opening a project or selecting its parent with chat hidden must allow editing, navigation, Changes, build, F5, debug, terminals and stop on the original. Preserve panel visibility. Hiding chat alone keeps the current workspace selected. Keep the existing on-disk change notifications and dirty-buffer conflict handling for edits made outside the IDE. If the chat host is down, local IDE and ordinary MCP operations still work. Do not wait for chat readiness or a thread lookup on this path. A failed restore of a child must still offer access to the original.
* Keep the current HTTP endpoint and stdio bridge contract. In `crates/mcp/src/bridge.rs`, `--mcp-stdio` without `--thread` supplies the launch directory. A matching folder alone does not mean the caller is an internal project agent. Preserve the distinction through initialize, tools/list and tools/call. Reuse `Origin::project` folder resolution for the original checkout even if the user switches projects. A deliberately opened standalone worktree is itself an original project. An explicit file path still targets its owning workspace.
* HTTP callers may supply neither cwd nor thread. With no explicit target use the active logical project's original checkout for Git operations and execution. This is per call. Recommend passing the canonical project path from list_projects across a sequence such as start, read output and stop, since the user can change projects. Preserve explicit project, path and machine resolution. Do not infer identity from which chat happens to be visible.
* In `handlers/files.rs` preserve open_file(path, line, column) and reveal_in_explorer as navigation requests. Show the requested file in its owning IDE with chat visibility unchanged. For `handlers/run.rs` resolve the handle once per operation. Retain the original terminal IDs, breakpoints, run state and output when the user visits another thread. Never launch chat, create a worktree or switch the user's branch as a side effect of these operations.
* External agents can work directly using their own tools and the IDE. Document chat operations in their tool schemas without suggesting delegation. A plain project open with chat hidden must not create even an empty conversation. Use the existing project title in the title bar until a thread is selected.

### Implementation defaults and scope

The entry-point defaults in the table above are settled. Use the following working assumptions for details left open, keeping them easy to revise. The first implementation preserves multiple local conversations and defers provisioning until first send or Open IDE. The draft selector locks at that boundary.

* For checkout projects the parent row opens the original IDE and its last local chat or the local list. Preserve multiple local conversations. An explicit New local chat action starts another. No synthetic Local thread or mandatory chat on project open. For providers offering only independent instances, the parent shows its original view and thread list. Selecting a conversation always activates its instance.
* Project + and the equivalent new-thread action in that project's chat default to isolation for eligible Git projects. Expose a clearly labelled local choice. Keep this policy in one function taking entry point, project capabilities and explicit mode. Explicit folder overrides keep current behavior. Other project types use their registered options. The standard file provider offers local only outside a repository. An error inspecting Git must never silently change an isolated request into local work.
* For Git worktrees pin at +, provision on first send or explicit Open IDE, whichever comes first. This preserves cheap empty drafts. Before provisioning show the pinned branch and short OID with an explanation that uncommitted changes are excluded. Never put a writable original editor beside an isolated draft.
* Start with ordinary checkout Changes, including newly created files as supported today. No cumulative diff, merge, PR, archive policy, automatic cleanup, dependency bootstrap, port allocation, or behavior triggered by agent completion in this feature. Existing status and unread indicators still work. Do not copy secrets, ignored files, dirty buffers, staged or unstaged edits into the checkout.

## 2. Boundaries and identity

```text
Desktop shell (GPUI)                         Other clients / MCP
  Projects rows  <->  ChatPanel + AppStore            |
       |                     |                        |
       v                     +---- ChatLink ----------+
  Ide (engine)                       |                |
    ProjectEntry                     v                |
      original handle          agent-chat-host        |
      child handles            thread actor + store   |
       |                       Git + harness          |
       +-- WorkspaceView             |                |
       +-- remote replica            +-- mcp-stdio -- Ide on project machine
              |
              +-- AttachThread --> remote engine --> same workspace resolver
```

All filesystem and Git decisions run on the machine owning the checkout. The host owns the durable association. The engine owns live IDE workspaces. Selection belongs to the viewing frontend. A background MCP request or remote attach can load a workspace without activating it in another window.

| Concept | Key | Storage and owner |
| --- | --- | --- |
| Logical IDE project | existing `ChatProject { machine, path }`, canonical original project file or folder | `Ide.projects`, existing saved project list |
| Host chat project | `ProjectId` for the original directory | Existing host store, found via AddProject(original dir) |
| Conversation | machine + `ThreadId` | Host thread events and snapshots |
| IDE selection | original project key + optional thread ID | Engine while shown, last selection in frontend state |
| IDE workspace instance | original owner + original or thread ID | Engine registry, per-instance state for independent models |
| Live event destination | `WorkspaceId` | Existing handle/view maps, valid for one engine lifetime |

Keep all three paths distinct. For the example, the Git root is `/src/shop`, the chat directory is `/src/shop/backend`, and the opened path is `/src/shop/backend/Shop.slnx`. Given worktree root W, the agent cwd is `W/backend` and the plugin opens `W/backend/Shop.slnx`. A folder project opens its mapped folder. Two solutions in one directory share today's host project ID. Store the exact original path on each new isolated thread to disambiguate them. Never use a branch name, title, list index or cwd alone as identity.

Keep `code-code-core` independent of the host runtime and `loft-protocol`. Put wire types in the existing patched protocol crate. Convert host records to plain engine descriptors in `crates/chat`. GUI and MCP already depend on this adapter. For the remote server, use the same adapter on the server side (add `code-code-chat` to the remote plugin if needed after checking the dependency graph). Do not link the host into the IDE or make the host call back into a running GUI.

### Plugin contract

The engine manages identity, selection, lifetime and event routing. Each registered project plugin defines the workspace choices for its projects and how to open them. A plugin author can add a choice, its settings and its behavior without adding a case to the engine, GUI, chat host, MCP router or remote protocol. Use the existing Rust plugin registry and declarative views. Dynamic loading of third-party binaries is a separate design question.

Add `crates/core/src/plugin/thread_workspace.rs`, re-export its public types from `plugin/mod.rs` and extend the object-safe `ProjectPlugin` trait with default methods. Keep discovery possible for an unloaded project. The following names describe the proposed interface.

| Contract | Implementation |
| --- | --- |
| `thread_options(&self, path)` | Return a serializable list of choices and a default ID. Each choice carries a stable plugin-scoped ID, label, description of what is shared, optional `Form` and a provisioning strategy. Use `PluginFuture` for asynchronous discovery. |
| `configure_thread(&self, path, choice_id, values)` | Validate on the project machine. Return a versioned, non-secret settings reference and optional display label. Reuse `plugin/view.rs` Form and FormValues. Keep secrets in plugin storage and out of thread events, logs, remote snapshots and MCP results. |
| `open_thread(&self, path, context)` | For a per-thread instance, return a fresh `Box<dyn ProjectModel>` for this thread. Context includes thread ID, choice ID and settings reference. Default delegates to the plugin's existing open. The registry calls this once per live key, including after reconnect or restart on demand. |
| `ProjectModel` | Continue to supply tree, views, actions, completions, text runner, run menu and agent context through current hooks. Own resource cleanup with the instance. Shared code renders the descriptions and dispatches actions. |

Keep user-visible choice IDs open-ended. A small set of reusable engine operations suffices for the first implementation.

* **Reuse original** shares the parent model and IDE state. This is the compatibility default for an unmodified plugin. Existing file plugins and the built-in folder adapter explicitly opt into a common checkout helper offering Local and, for eligible repositories, Worktree. Git eligibility is checked only after that opt-in. A settings directory inside a Git repository does not imply support.
* **Mapped checkout** uses the Git service in sections 3–4 and opens the plugin at the corresponding path. Only this operation requires branch, pin and worktree fields.
* **New instance** calls the plugin factory with a distinct key, even when the path equals the original. Multiple custom options can use this operation with different settings, labels and model behavior. Plugin-specific resources are owned and initialized by the plugin. No artificial project paths or Git probes. A plugin needing a new engine primitive can propose it separately.

Audit automatic Git paths too. Gate branch discovery in `ide/entries.rs`, Changes subscriptions and host checkpoints by declared filesystem capability. Record this capability in the binding for the host, with legacy behavior when absent. Never snapshot a private settings directory. For independent providers that store credentials beside configuration, use an empty per-thread agent working directory under the chat home, separate from configuration. Derive routing from the thread binding even when cwd differs from the original directory. Keep configuration access inside the plugin.

The registry validates unique IDs and a valid default. Resolve defaults per entry point. For checkout projects the interactive and MCP defaults differ as specified in section 1. Look up the current provider by registered project kind on the owning machine. Validate that the selected choice is still offered before creating or reopening. On unsupported option, missing provider or unreadable settings, preserve the saved binding and offer retry. Never reinterpret a saved plugin project as a folder. An existing thread keeps its chosen option when plugin defaults change.

**Creation flow.** All frontends request the same options through the engine. A single option without fields starts directly. Multiple options use the title-bar selector. Render any requested form with the existing form renderer. Cancel leaves the previous selection and draft intact. Send the validated choice to the host. A new-instance binding can be opened immediately without waiting for a message. Reopen or attach via the registry on the project machine. Show only the actions offered by the selected model. Keep the Git-specific draft selector behavior in the checkout helper.

**Durable binding.** Add a serde-defaulted optional `Thread.ide_binding` in the patched chat protocol with original project path, registered kind, option ID, versioned opaque settings reference and creation request ID. Use primitive wire fields, with conversion in `crates/chat`. Add a dedicated `CreateProjectThread` request for shared Local and independent plugin bindings so older hosts cannot silently ignore the binding. Persist it atomically at ThreadCreated. Git creation also writes this common binding and adds checkout-specific origin metadata. Store owner and request ID only once. Update the option ID atomically with draft destination changes. The host can keep `ThreadWorkspace::Local` for a new instance using a provider-approved cwd. That enum describes the agent filesystem location only. The IDE resolves model sharing through the plugin option. Existing records without a binding preserve their legacy behavior. Exact lookup, retries, list filtering and snapshots use the common binding for every provider.

**State and tools.** Keep per-thread instance state under (owner, thread ID), separate from the existing per-path state. Add a serde-defaulted entry list and route state reads and writes through a key-aware accessor. Never persist live connections. Resolve tools, results, cancellation, activity waits and document/view IDs through the bound workspace even if two models have the same path. Reject ambiguous path-only resolution. Reuse the same handle for two clients of one thread. A change to the parent configuration must invalidate affected live instances through the existing close guards and plugin reopen flow. Do not silently reconnect a running operation to a different resource.

**Example implementation in `crates/plugins/sql`.** SqlPlugin advertises a single new-instance choice. It loads the existing server configuration through SqlServer::open, which creates its own Session. Share the configured server and credentials source. Give each thread its own query documents, results, context selection, tree state, connections and cancellation target. All sessions access the same underlying database. Do not promise data isolation. No branch picker or terminal. Keep every server-specific rule and label inside this plugin.

### Optional plugin builds and extension test

1. Today `Cargo.toml` requires the SQL plugin and `src/main.rs::plugins` always registers it. Make the binary dependency optional behind a default-enabled Cargo feature. Keep imports and conditional registration in the application assembly layer. Build and run the binary without that feature. Explicit workspace-wide builds can still build optional workspace members. Verify the binary's dependency tree separately.
2. Remove domain-specific presentation from shared code. Move project icon metadata from the fixed `plugin/icons.rs::KINDS` list into plugin registration, provide generic fallback icons for remote clients and let tree items specify supported icon tokens instead of matching database object names in `gui/src/ui/icons.rs::tree_icon`. Use the document's declared extension for grid export in `gui/src/workspace/grid_view.rs`. Generic file editing and syntax highlighting remain independent of installed server plugins.
3. In `mcp/src/tools/{definitions,schema,mod}.rs` keep generic capability-based tools and descriptions. Move provider-specific verbs, fields, examples and execution semantics into plugin-supplied descriptions, actions and agent briefs. Filter tools/list by registered capabilities even for clients without a selected project, and reject unavailable operations during execution. Preserve public tool names for existing clients. Avoid exposing unregistered providers in menus, forms or suggestions.
4. Add a test-only plugin with an arbitrary kind and two new-instance options, one with a required configuration field. Register it only in the fixture. Verify generic discovery, validation, creation, separate state at the same path, restore, new model actions, scoped MCP tools and remote rendering with no client-side plugin. Adding this fixture must require no changes to the common dispatch logic. Document the minimal registration and hooks for plugin authors.

## 3. Host protocol and persistence

### Creation and caller identity

For new clients, persist a serde-defaulted optional chat role on Thread independently of ide_binding. The host sets Project for CreateProjectThread and CreateWorktreeThread. Add a dedicated CreateLeadThread request for the Lead screen and @lead creation, including explicit folder overrides. Never mark a child project thread as Lead just because a Lead requested it. Persist the role at ThreadCreated. Preserve legacy CreateThread for compatibility. A missing role on an old record must never infer Lead solely from a folder.

Use a single entry-point policy across clients. A direct Local project creation uses CreateProjectThread with the shared option. A Git draft created by + uses CreateWorktreeThread and retains its origin if toggled to Local. A direct Local thread has no pin. Do not construct one from the current branch on resume. Non-checkout providers also use CreateProjectThread with their validated binding.

### Git checkout data model

In `crates/agent-chat/protocol/src/model.rs` reuse `Thread.workspace`. Add a serializable `CheckoutOrigin` with these fields, in the host machine's path syntax.

| Field | Meaning |
| --- | --- |
| `base_branch` | Original branch name at + |
| `repo_root`, `common_dir` | Original checkout root and canonical Git common directory for repository validation |
| `relative_path` | Project path relative to repo root, empty for root folder |
| `base_oid` | Full commit object ID, independent of branch movements |
| `worktree_name` | Stable, host-generated worktree name reserved in the draft |

Add `checkout_origin: Option<CheckoutOrigin>` on `Thread` with serde default and omission when absent. Keep it through draft destination changes, including Local, so the pinned base survives. Read owner and retry identity from ide_binding. Thread.workspace alone decides where to run. Preserve the existing tagged representation, update all constructors and pattern matches. Store the branch name in `NewWorktree.base = Some(WorktreeBase { branch, remote: None })`, then in `Worktree.base`. Carry origin across that transition unchanged. Store W in `Worktree.path`, the generated branch in `Worktree.branch`, and the mapped project directory in `Thread.cwd`. While NewWorktree is pending use the intended mapped cwd and gate all consumers until ready. For a Local Git draft use the actual original directory. Missing workspace in old JSON still means Local. Missing origin on an isolated record requires explicit recovery, never a guess at main.

```text
CreateThread (existing)            -> Local
CreateProjectThread                -> Local filesystem + plugin-defined IDE binding
CreateWorktreeThread               -> NewWorktree (pinned, no files yet)
NewWorktree <-> Local              -> same unstarted draft, explicit user selection
NewWorktree + prepare succeeds     -> Worktree (validated and persisted)
NewWorktree + prepare fails        -> same draft, error and retry
Worktree + path missing/mismatched -> unavailable, preserve history
```

Preparing and unavailable are transient UI/operation states. No new meaning for Released. No new database or second durable mapping in the IDE. Check actual event replay and snapshot round trips through the pinned loft-store dependency. Keep the existing Agentloft attribution headers accurate when editing copied files.

### Calls and events

In `crates/agent-chat/protocol/src/lib.rs`, `core/src/lib.rs` and `connect/src/lib.rs` under `crates/agent-chat` add explicit operations. These are Rust-level contracts, encoded by the existing request protocol.

| Request | Result | Rules |
| --- | --- | --- |
| `CreateLeadThread { project_id, harness }` | `Response::Thread` | Persist the originating Lead role for this conversation, without a project workspace binding. |
| `CreateProjectThread { project_id, harness, ide_binding }` | `Response::Thread` | Persist the validated plugin choice with the new thread. No Git provisioning. |
| `CreateWorktreeThread { project_id, project_path, project_kind, harness, request_id }` | `Response::Thread` | Resolve original and pin before a single ThreadCreated event. No intermediate Local event. |
| `SetThreadWorkspace { thread_id, worktree, base: None }` (existing request) | `Response::Thread` | Change the destination of an eligible draft via its actor. Preserve the pin. Reject a supplied base. |
| `PrepareThreadWorkspace { thread_id }` | `Response::Thread` | Idempotent. Validate an existing ready checkout or create it once. No user message. |
| `GetThreadWorkspace { thread_id }` | `Response::Thread` | Exact lookup from persisted thread, no actor start, no creation. Used by headless routing, restore and reconnect. |

Use a random request UUID per + gesture, reused on transport retry. Persist it in ide_binding and serialize creation by request ID in the host. On retry return the existing matching thread, reject mismatched owner or options. Use the store's thread records to rebuild this index after restart. A second intentional + gets a fresh UUID. Leave `CreateThread` and `start_thread` local for compatibility. Implement SetThreadWorkspace for explicit draft changes only. Create the initial isolated draft atomically. A dedicated request prevents an old host ignoring a new optional field and starting in Local.

Extend `core/src/workbench.rs` list and ThreadOutcome JSON additively with workspace kind, original project path, branch, base branch and OID where applicable. Keep old fields and keep ReadThread returning transcript text. Filter by exact owner **before** the list's current 200-row cap when listing by IDE project. Provide a scoped list request or equivalent host-side filtering for this. Keep legacy local directory history. Exact restore and MCP lookup must work outside that page. Also filter the subscription/snapshot path in chat-ui, which can bypass list JSON. A prepared thread remains in the original host project. Never AddProject(W) for it.

Check both chat handshake ends including the pinned loft-client and host bridge. Advertise capability or bump `loft_protocol::PROTOCOL_VERSION` consistently, test version mismatch and ensure unsupported isolation fails visibly before a turn. Upgrade host and clients together where required. Keep this separate from code-code remote protocol negotiation.

## 4. Worktree creation on the project machine

Add `crates/agent-chat/core/src/worktrees.rs` with blocking Git helpers and injectable worktree root. Pass the root through CoreOptions from `crates/agent-chat/host`, based on the resolved chat home (honor --home and AGENT_CHAT_HOME). At + generate a short, readable, filesystem-safe name such as `cedar-7f2a91` using a random suffix and check for collisions. Persist it before responding. Use `<chat-home>/worktrees/<worktree_name>` and branch `code-code/<worktree_name>`. Keep the name independent of the conversation title. Never silently change it at prepare. Reject placement inside the source checkout or an unrelated existing directory. Never use the special disposable chats directory.

1. On + resolve the original project from the engine key. Pass its exact path, kind and original directory. On the host canonicalize the path, confirm its containing directory equals the registered chat project root and ensure it is a supported file or folder. Resolve the Git top level and common directory using Git in that original directory. Normalize relative Git output against the command cwd. Validate containment and compute the relative project path.
2. Read the full symbolic HEAD ref, resolve its commit, then recheck symbolic HEAD and HEAD commit. Retry a bounded number of times if inconsistent, otherwise report concurrent checkout. Persist only a coherent pair. For detached HEAD or unborn branch report that a checked-out branch with a commit is required and offer explicit local chat. Never fetch, pull, switch, stash, commit, or pick a default branch. The snapshot is taken when the host accepts +, before the draft is returned.
3. At prepare validate original repository identity and pinned object availability. The current branch may now differ. Verify the mapped project exists in the pinned tree before provisioning when possible. Run the equivalent of `git -C <original-root> worktree add -b <generated-branch> <W> <base-oid>` with separate process arguments, no shell interpolation or force flags. Use noninteractive Git and clear inherited Git environment overrides that could redirect the repo or index. Run blocking operations via Tokio spawn_blocking. Never hold the store lock across Git.
4. Validate the registered worktree, canonical common directory, branch and initial HEAD, project type and mapped path containment after checkout. Reject symlinks escaping W. Recheck that the mapped cwd matches the project directory. On ordinary later reopen allow HEAD to advance with commits. Report a replaced directory, unexpected branch or missing project without opening Local.
5. The thread actor is the only writer during prepare. In `core/src/thread.rs` add a prepare command and async gate in the existing `run` command loop before synchronous `on_command`. Await the blocking task only for that thread, then commit ThreadUpdated with cwd and workspace together and update the actor's own copy before dispatching any work. Resolve the waiting reply after commit. Concurrent prepare and first-send requests serialize through the same mailbox. No background task may independently overwrite the thread.
6. Cover SendMessage, Steer when idle, Enqueue, SendQueued, resume, handoff and any path that starts a session or checkpoint. Audit internal calls to `send_message` too. Put a final ready check at session/turn start. AgentInfo, file completion and prewarming must defer or indicate an unprepared draft, never launch a harness in the original or create a checkout merely by rendering. Guard `workbench.rs::root_dir` for drafts. Validate a ready path before new turns. Existing checkpoints should receive the mapped cwd. Keep existing session IDs scoped to the same folder.
7. For a lost reply, reread the durable record. For a crash after Git succeeded but before commit, adopt only the expected registered W with the matching repository, generated branch, pinned initial HEAD and valid mapped path. If ambiguous, surface the actual path and error and leave files intact. If a Git operation fails, preserve draft text and attachments for retry, with no turn or harness started. Never auto-delete, reset, prune or force reuse. Do not let existing empty-thread dismissal or delete_thread remove a prepared checkout or erase its only association silently. Keep destructive operations on managed threads unavailable pending a separate lifecycle decision.

## 5. Engine changes in crates/core/src

### Represent more than one live workspace

* In `ide/entries.rs` keep ProjectEntry.path, dir, kind, name, detail and existing local/remote fields for the original. Add a child collection per owner keyed by thread ID, holding a validated descriptor and a local model or remote workspace handle. Factor shared handle, dirty, shutdown and disconnect operations out of the original entry. Keep unloaded threads as inexpensive chat metadata. Never append a managed child to Ide.projects, SavedProject or WatchProjects.
* Add `ide/thread_workspaces.rs`. Define `ThreadTarget { owner: ChatProject, thread: String }`, `WorkspaceKey { owner, instance: Original | Thread(thread) }` and a plain `ThreadBinding` carrying target, state, original kind, choice ID, settings reference, cwd and optional Git data. Shared Local conversations map to Original. Independent plugin models always use Thread(thread). Legacy folder override keeps D-30 routing. Expose `ensure_workspace(binding)`, `handle_for(key)`, `owner_of(WorkspaceId)`, `key_for_path(machine, path)` and `select_thread(target, binding)`. Resolve indices from keys at use time. Revalidate owner after every await.
* In `ide/mod.rs` keep `active()` as the parent index for existing project management code. Add a selected thread independent of panel visibility. Keep `loaded_workspace(ix)` explicitly original. Add a key-based local loader for callers. Make `current()` return the selected handle. Represent pending, unavailable and no project distinctly so a pending child never falls through to the start page or original. Make `loaded()` and `loaded_here()` enumerate all live handles exactly once. Preserve the existing start and Lead behavior.
* Extract validation and mapping from `ide/worktrees.rs::target` and `git.rs::same_file_in_worktree`. Run filesystem validation off the UI thread. Check registration, canonical path and exact owner. On the engine thread use `plugins.open(mapped_path, original_kind)` and `new_workspace` for the child. Existing `attach(ix, opened)` mutates the owner's name/path, so split out model construction. Do **not** call `switch_project_worktree`, `open_project` or `add_project` for thread selection. For mapped checkouts check for an existing physical handle before opening, including concurrent MCP and GUI loads. If a standalone project already owns that path, report the collision without creating a second writer. If a managed path is opened manually, focus its existing owner and thread.
* Preserve explicit user branch switches on the original. Keep its branch label current even while a child shows. A child status bar represents its own checkout. Distinguish the existing replace-project worktree switch from changing branches in place. Disable replacement for a managed child or for an owner with attached bindings that would be orphaned, including MCP. Do not silently reparent children. Guard branch switching in a managed checkout while its recorded branch is fixed.
* In `ide/project_paths.rs` preserve project-name lookup for original rows. Resolve physical file paths by canonical deepest containing workspace on the specified machine, reject ambiguous matches. In `ide/activity.rs` include children in workspace observation and filter waits by workspace key. Keep file watching, Git status, language server, editor, terminals, run/debug and plugin state on the existing Workspace. Audit caches keyed only by owner or repository common directory. A Git index and status belong to a checkout. Share only explicitly global services.

### Selection, state and closing

In `ide/window.rs` separate panel visibility from selection. Today show_chat can activate a different project and take_chat_thread consumes a one-shot string. Route both through stable selection. Hiding or showing chat preserves the selected workspace. Explicit parent activation opens Original even if the same parent index was active. Incidental refresh, focus, reorder and reconnect preserve the child. Announce a consistent selection to observers once, using the existing projects-changed path.

In `state.rs` add a serde-defaulted list keyed by ChatProject with selected thread ID, last local thread ID and optional expanded state. Persist the original active project as before. For file checkouts use the existing per-path `ProjectState` for each mapped path, including active file and open tabs. Never serialize WorkspaceId, project indices, checkouts as top-level projects or a second authoritative copy of the Git binding. Review state pruning to retain child paths and independent instance keys. Maintain existing chat agent choices, active order, unread and elsewhere mappings keyed by machine and original directory. Scope new isolated IDs by exact owner before rendering or closing. On old state, migrate last shown local thread when unambiguous. For two owners in one directory keep legacy local history shared.

Restore the last selection through an exact host lookup even when chat is hidden. Reattach a ready child lazily. Show a draft without provisioning. On missing host, missing W, wrong project, closed owner or plugin failure, show an unavailable state with retry and an explicit Open original action. Never recreate over a missing checkout or resubmit a prompt. Ignore completions from a previous session after disconnect.

Update `ide/entries.rs`, `ide/mod.rs`, `ide/machines.rs`, GUI `shell/projects.rs` and `close_guard.rs` together. Aggregate unsaved files across all children for project close and quit, including remote refusal. Cancel leaves every handle alive. Save/discard targets the actual workspace. On confirmed close or shutdown release each model, watcher, process and replica once through normal IDE teardown. Closing a chat tab only changes visibility/active membership. Do not tear down its worktree, stop a background agent or discard buffers. No new promise to restore live processes or unsaved memory after process exit.

## 6. Desktop and chat UI

### Desktop title bar

Move the selected thread name and the entire left-hand switcher from the project chat header into the title bar. Right-align them in the existing title bar space above the left column, immediately before the document area. The thread controls apply to both the chat and the IDE below. The required left-to-right order is **thread name → + → active dots → Threads**.

```text
┌──────────────────────────────────────────────────────────────────┬──────────────────────────┐
│ ☰ code-code             Authentication   [ + ][ ● ○ ][ Threads ] │ tabs         Run / Debug │
├──────────────────────────────────────────────────────────────────┼──────────────────────────┤
│ Projects   │ Chat                                    Artifacts × │ IDE                      │
└──────────────────────────────────────────────────────────────────┴──────────────────────────┘
```

* In `crates/gui/src/workspace/title_bar.rs` extend `render_left_part` with a flexible spacer and the right-aligned thread group. Keep menu and macOS traffic-light clearance on the left. Keep the existing document tabs, run toolbar and window controls usable. When the left column is hidden, reserve a compact slot in `render_title_bar` before the toolbar. Render the same controls in the draft and unavailable layouts. With no project, omit the group.
* In `crates/agent-chat/chat-ui/src/chat.rs` provide an explicit embedded desktop mode. Remove the switcher and title from `render_header` in that mode only. Keep connection status, work/artifacts menu, header extensions and the chat close button there. Check the list header in `chat/threads.rs` for duplicate actions. Preserve Lead, standalone and phone layouts.
* Extract the existing `chat/active.rs::render_thread_switch` into a reusable control with a title-bar layout. Change visual order, keyboard order and grouped-button corner indices together. Keep the dots in their current internal order, retain hover/click, active and unread indicators, and omit the middle segment when empty. Anchor the popup so it opens below the trigger and stays inside the window. Keep interactive regions out of window dragging and double-click maximize handling.
* Expose the control through `shell/agent_chat.rs` and `shell/chat_panel.rs` to `WorkspaceView.panels.chat`. Bind it to the selected owner even when the chat panel is hidden. Reuse its store and selection coordinator. Avoid a second ChatView or connection. Observe automatic title changes, rename, active membership and unread changes, including while the chat is hidden. Truncate the name first with a full-title tooltip, then compact the dots trigger if necessary.
* + creates a thread for the selected original owner and reveals chat. Dots switch the whole chat/IDE pair. Threads opens the existing list, revealing chat if hidden. Browsing the list preserves the selected title and workspace until a thread is picked. With no selected conversation show the project name and keep + and Threads accessible. Hiding chat with × leaves the title bar and IDE selection intact.

### New thread destination

The following layout applies to the standard Git checkout options. For other providers use their registered labels and forms. Hide the selector for a single option without configuration.

Use the thread-name slot in the desktop title bar for the destination selector while the new conversation is a draft. Keep the existing +, dots and Threads group immediately to its right.

```text
                       cedar-7f2a91 ▾   [ + ][ ● ○ ][ Threads ]
                       ┌──────────────────────────────────────┐
                       │ ✓ Worktree   cedar-7f2a91            │
                       │              from develop @ a81bc42  │
                       │   Local      develop                 │
                       │              Original project files  │
                       └──────────────────────────────────────┘
```

* Show the actual planned name immediately after +, before the first prompt. On opening the menu refresh the branch in the original checkout on its machine. Local means the branch currently checked out there, regardless of its name. If it has changed since +, show the live Local branch and the original pinned worktree base separately. Do not run git switch or checkout.
* Choosing Local updates the same thread to `Local · <current branch> ▾` and shows the original IDE immediately. No worktree or branch is created. Returning to Worktree restores the planned name and original pin. Keep message text, attachments, model and settings in both directions. After the thread starts, show its conversation title in the same slot and expose the destination in its tooltip.
* In `store.rs` send SetThreadWorkspace to the host. In `core/src/lib.rs` route it through the same thread actor as prepare and send. Accept only drafts created with a checkout origin. On a successful change commit workspace and cwd together in ThreadUpdated, invalidate any cached target and apply selection through the coordinator. Keep the previous pair on error. Disable send and Open IDE while switching. A late reply for another selection cannot take focus.
* Proposed boundary for the first implementation: allow changes until first send or explicit worktree preparation. Reject changes after a session, queued message, turn or checkout creation, including partially provisioned files. Serialize races in the actor and recheck eligibility there. Once locked, show the destination read-only. Moving existing work between checkouts is outside this feature.

### Selection and navigation

Use one selection coordinator in a new `crates/gui/src/shell/thread_selection.rs`. All view actions request selection there. It is the only desktop path that commits a different project/thread pair.

1. Capture the owner key and monotonically increasing selection generation. Resolve the thread using the known host snapshot or exact lookup via `crates/chat/src/threads.rs`. Check the thread belongs to that owner. Validate or attach its workspace without activating. Never hold a Model borrow, RefCell borrow or GPUI context across an await.
2. While loading, show matching pending content or keep the previous pair together behind a loading indication. Do not allow actions for B to run on A. If the owner closed, the machine reconnected or a later selection won, drop the selection result. The host can still finish preparing a background thread.
3. Commit both selected thread and handle in one engine update. In `shell/mod.rs::sync` reuse the existing views by WorkspaceId, including hidden ones. Render draft/error content explicitly in place of the IDE body, keeping Projects and Chat usable even without a child handle. Today the shell renders its panels via the current WorkspaceView. Factor out the shared panel layout or provide a dedicated pending layout. Never manufacture a writable placeholder Workspace. Restore focus once the right view exists. Apply host ThreadUpdated to the displayed IDE only if it matches the current target. Stream/status changes alone never activate a thread.
4. Keep `shell/chat_panel.rs` caching AgentChat by original ChatProject. Key its Git summary by physical workspace or replace it atomically on selection. In `shell/chat.rs` and `agent_chat.rs` carry the originating thread through OpenFile, ShowChanges, OpenTurnDiff, RunCommand, subagent and artifact events. Resolve relative paths against that thread's cwd. Select the corresponding view before UI navigation. For a delayed command address the captured handle, never reread current_view to infer its destination. Keep artifacts tied to thread ID. Clear stale git subscriptions and ignore background updates for a different selection.
5. In `agent-chat/chat-ui/src/store.rs` introduce a project creation context supplied by the embedder and a typed selection request event. Keep standalone chat and Lead behavior without that context. Route `new_thread`, Open::New, /new, list, dots, keyboard navigation, activation from another client and restored selection through the same policy. Split request from programmatic apply so opening the same ID causes no feedback loop. Preserve the existing model, effort, harness and permission pickers. For explicit folder selection keep the old local creation path and D-30 mapping. Prevent changing folder on a pinned draft without explicitly starting another thread. Never rely on Open::Latest to choose a local conversation after isolated threads exist.
6. In `shell/projects_panel/{agents,rows,tree,mod}.rs` extend AgentWatch's existing per-machine snapshot. Render expandable child rows below their project in both list and tree views. Use active order plus running/waiting threads, deduplicate by ID, and keep older conversations reachable through the list. Show title, working/waiting/unread and the provider’s optional destination label. Keep parent detail bound to original. Parent + must work even when a different project is active or chat is hidden. Stop click propagation. Keep keyboard project numbers, drag/drop, context menus and project counts based on parents. Reuse existing dots as shortcuts during migration. Do not start a store, harness or IDE per visible row.
7. For `shell/projects.rs::project_of`, project shortcuts, window tools and branch picker, resolve child ownership by WorkspaceId. Audit `shell/mod.rs::on_event`, including prompts currently sent to current_view. Carry the originating workspace for interactive prompts where needed. Suppress stale focus and prevent background terminal or debugger events switching the selected pair. In `gui/src/panels/changes.rs` ensure initial refresh on attach or reshow and subsequent disk changes use the mapped checkout. Check existing diff, stage and revert operations with identical filenames in two children.

### First send and background work

```text
+ on Shop   -> original key -> host CreateWorktreeThread -> pinned draft T
first send  -> host actor T -> prepare W -> persist ThreadUpdated(T, W, cwd)
             -> session and checkpoints use cwd -> agent tools carry T
host event  -> AgentWatch / AppStore -> if selected T, attach W and render
MCP(T)      -> independent exact lookup -> same engine handle, no focus change
switch to U -> keep T running -> later T events only update T and its badge
```

A client may explicitly prepare first to show progress. Only one code path sends the user message. A ThreadUpdated event must never send it again. If send acknowledgement is lost, reconcile the transcript before offering retry. A successful checkout with failed IDE attach is a recoverable display error. Show that the agent may be running, retain its chat and allow retry of attach alone.

## 7. MCP and headless routing

The existing bridge passes `--thread` and `_meta["code-code/thread"]` plus folder. Keep them. Today `caller.rs::Origin::project` falls back to folder containment and `handlers/mod.rs::from_caller` inserts the parent path. A worktree outside the project would lose its owner or operate on the visible project.

* Add an asynchronous resolver in `crates/chat/src` using the existing ChatLink, runtime and client. For a known thread ask its local host for the exact record on cache miss, even in `code-code serve` with no GUI. Convert to a validated engine binding. Cache a successful live mapping by machine and thread only while its owner and handle remain valid. Check the bridge cwd against that binding. No dependency on an AppStore event arriving first. Do not query via MCP itself.
* In `crates/mcp/src/lib.rs` run that resolution asynchronously for Request::Caller and tool calls. Keep the engine message loop responsive. Change `caller.rs`, `protocol.rs` and `handlers/{mod,target}.rs` to carry a typed resolved target alongside ToolArgs through handshake, tools/list, server, window and plugin tools. Retain the logical owner for chat and project management, use the workspace instance key for workspace operations. Ensure Caller::of gets the mapped project's plugin capabilities and physical path. Propagate lookup failures explicitly instead of treating a missing managed binding as Lead. Keep present behavior for genuinely unscoped clients and the Lead.
* Do not encode the child as an extra project in a list or rely on text substitution in from_caller. Update Target::workspace, show, label, project_of_call, resolve, path_and_workspace, shown_project and direct loaded_workspace calls including `handlers/views.rs`. Distinguish the caller's thread from a `thread` argument naming a conversation to inspect. Ordinary reads, builds, tests, Git, debug, terminal and activity waits must not activate a UI. Only explicit UI navigation selects the pair.

| Caller or arguments | Resolution |
| --- | --- |
| Managed T, no project/path | T's handle even if user is on U |
| T names its own logical project or mapped path | Retain T for workspace tools |
| T passes a file in W | T, with existing absolute-path and ownership validation |
| T gives a conflicting path in another checkout | Reject mismatch, require an explicit unambiguous other target |
| Explicit different project or machine | Preserve intentional cross-project routing using the named target and current permission rules |
| Chat tools from T | Original chat directory and exact owner, preserve caller-thread defaults where already supported |
| Independent plugin instance | Resolve by owner and thread, even when cwd is shared |
| Legacy Local or explicit elsewhere | Existing D-30 behavior, including the elsewhere owner's project |
| Unknown thread or unresolved managed target | Error for scoped operations, never the active project |
| External stdio client, no thread, known project cwd | Preserve cwd-based project resolution even when another project is active. No chat host lookup. |
| Lead or external client with no explicit checkout or matched cwd | Resolve the named or active parent, then use its original handle for checkout projects. Never inherit a visible child. Keep existing no-project behavior. |
| Explicit @lead chat, explicit workspace path or specific existing thread | Honor that explicit target. Never change the existing conversation binding. |

### MCP creation contract for send_chat_message

For eligible Git projects MCP callers must be able to choose the original checkout or an isolated worktree for each new thread. The choice belongs to the new thread, independent of the caller's checkout and the GUI default. For the standard checkout provider, resolve an omitted mode to Local in the MCP handler before calling the shared factory. Advertise Local as the MCP default in discovery and tool help. Keep the interactive + default separate. No caller-role detection is required to default a new MCP project thread to Local.

The normal delegation call from the Lead or an external client is equivalent to explicitly requesting Local.

```json
{"project":"Shop","new_thread":true,"text":"Implement the search filter."}
```

```json
{"project":"Shop","new_thread":true,"workspace":"local","text":"Investigate my uncommitted changes."}
```

```json
{"project":"Shop","new_thread":true,"workspace":"worktree","text":"Implement the search filter."}
```

| Mode | Destination | What the agent sees |
| --- | --- | --- |
| `local` | Original project directory on the project's machine | Current branch and on-disk changes, shared with the user and other local threads. No Git operation or branch pin. |
| `worktree` | Fresh checkout owned by the new thread | Original project's checked-out branch and exact HEAD at creation, excluding uncommitted edits. Use the same host operation as project +. |

1. For file projects advertise these two choices in `crates/mcp/src/tools/definitions.rs`. For general clients expose option discovery through a project-scoped `list_thread_workspaces` tool. Accept a registered string ID and optional workspace_options form values for configurable providers. Validate through the same registry as the GUI. In `handlers/chat.rs::send_chat_message` validate before creating a thread. Explicit workspace requires new_thread=true and a project, excludes thread and folder, and rejects unknown modes. Preserve explicit folder overrides and the separate @lead chat. Apply Local when an MCP call creates a Git project thread without workspace or folder, including creation when no latest thread exists. For other plugins use the registered default. Reject explicit worktree on a provider that does not offer it. Existing conversations keep their binding.
2. Resolve the original owner from the caller or explicit project. In `crates/chat/src/threads.rs` carry the choice on Thread::New. Pass validated independent options through CreateProjectThread. Local uses the original directory. For worktree pass the exact owner path and kind to CreateWorktreeThread and send the message by returned ID. Do not register an isolated thread as an elsewhere folder. Forward the choice unchanged to remote machines. Neither mode changes UI selection.
3. Preserve thread_id in the response and report actual workspace and cwd. For Git worktrees also report branch, base branch and pinned OID. Expose the same binding in get/list. On provisioning failure return the error and any created thread ID for retry. Never retry as local. Keep latest-any lookup separate from latest-local and scope both to the owner. Update MCP reference and agent instructions.
4. Test all three examples from an agent in T1 while the UI shows T2. Assert local sees an uncommitted file in the original, isolation sees only its pinned commit, and neither uses T1 or T2. Check local and remote calls, omitted mode, invalid combinations, unavailable Git and unchanged tools/list compatibility.

### What agents should hear from MCP

Audit at revision `114778e`. The connected server's `get_agent_instructions` returned the bundled DEFAULT verbatim. That tool returns the editable suggestions only. The initialize response also includes the server preamble, scoped Caller instructions and the plugin's optional agent brief. Clients that skip initialize.instructions miss the latter context. Keep project identity, routing and capability facts independent of editable suggestions.

#### Corrections that apply to the existing server

| Source | Current risk | Required change |
| --- | --- | --- |
| `crates/core/src/agent_instructions.rs::DEFAULT` | Every caller is advised to delegate substantial project work. A project agent can hand the same job to another agent recursively. | Distinguish coordination from execution explicitly. Project agents carry out their assigned task. Lead coordinates across projects when delegated work is appropriate. Treat an unscoped external client separately from a confirmed Lead. |
| `crates/mcp/src/protocol.rs::INSTRUCTIONS`, `caller.rs::Caller::instructions`, `tools/schema.rs::project` | The global message and schema default to the visible project, then the scoped message defaults to the caller's project. | Give a single consistent precedence rule. When no project, path or machine is specified, scoped workspace calls use the caller's project. For Lead and unscoped external clients the visible selection can supply the parent project. Default to the original checkout of that parent. Describe explicit path handling separately. |
| `handlers/activity.rs::get_editor_context` | The suggestions assume it always returns the user's visible selection. It actually resolves the call target. | Say which workspace is inspected. Avoid claiming a background caller knows what the user sees. |
| `protocol.rs`, `tools/mod.rs::catalog`, plugin `agent_brief` | Every caller is taught build, run and terminal operations and told every tool is available, even when tools/list filters them. | Describe only supported capabilities. Use the same feature checks as the catalog. For unscoped clients advise checking the target's capabilities. Keep plugin semantics in the plugin brief. Use appropriate checks for the task. Avoid launching apps or changing external resources merely to verify a response. |
| `agent_instructions.rs`, `gui/src/shell/window_tools.rs` | Always recommending show_chat can steal focus and fails in headless mode. | Use only when available and intentionally presenting a thread. Polling, follow-ups and background work must preserve selection. |
| `crates/chat/src/threads.rs::WORKING`, `tools/definitions.rs` | The prose mentions waiting again only for running. A timed wait may also return waiting_on_background_work. Omitted thread arguments can resolve to the most recently changed conversation. | Retain machine, owner and exact thread_id. Reuse for the same task, including follow-ups, checks and stop requests. Check open_requests before waiting again. Distinguish pending work, timeout and terminal outcomes. Do not infer completion from return of a wait. |

### Caller-specific instructions

**Only a confirmed Lead receives built-in delegation advice.** Choose the role before composing instructions. Never send everyone a combined prompt with conditional sections for other roles. Keep tool access and workspace routing independent of the wording.

| Caller | Generated content |
| --- | --- |
| External client over HTTP or stdio | Technical facts only. Identify the resolved project when known, supported tools, arguments, defaults and effects. No workflow advice, delegation suggestions, preferred agent, polling recipe or instruction to open chat. Chat tools remain available to explicit callers. |
| Internal project agent | Same facts plus its assigned thread and workspace. Carry out and verify the assigned task there. |
| Lead | Technical facts plus the coordination instructions below. |
| Ambiguous legacy origin | Technical facts only. Preserve existing routing errors for invalid thread IDs. |

1. In `caller.rs` resolve role separately from `Option<Caller>`, which currently expresses project scope only. An external stdio client may have a matching project cwd. Both the Lead and an HTTP caller may have no project. Neither cwd, lack of a project, client name nor a tool's target `project="@lead"` establishes Lead identity.
2. With no caller thread, classify as external without contacting the chat host. For internal threads persist the originating chat role at creation in host metadata, including Lead threads started in a different folder and project threads started by a Lead. The latter are project agents. Populate the role from the owning chat in both GUI and MCP creation paths. Resolve it by caller thread ID on the owning machine. Preserve D-30 owner mapping for older records. Missing or ambiguous evidence never grants the Lead prompt.
3. In `protocol.rs` compose initialize.instructions from the technical preamble, available capabilities, project brief and only the applicable role text. Keep generic tool descriptions factual, including send_chat_message. Put the Lead block in a separate server constant. Avoid embedding it in the shared DEFAULT, a plugin brief or the editable file.
4. In `crates/core/src/agent_instructions.rs` make DEFAULT an empty template for user-authored instructions. Keep File → Open Agent Instructions editable. Append nonempty custom text verbatim for all roles. Preserve existing files on disk. Keep an exact fixture of the previous bundled default. Treat an unchanged generated copy as the retired default at runtime, with a clear migration note in the editor or docs. Never strip parts of a customized file or modify it on read.
5. Keep `get_agent_instructions.path` and `text` for the editable suggestions. Return custom text verbatim. Return empty text for an absent file or an exact copy of the retired template so legacy clients cannot accidentally consume the old advice. Expose a separate additive `instructions` field for the effective role-specific handshake text, generated by the same helper. Flag an unchanged legacy template as inactive without sending its contents. Pass resolved origin through `handlers/mod.rs` to `handlers/instructions.rs`. Update the tool description, suffix test and docs to distinguish editable content from effective instructions.

**Lead-only text**

> Identify the target project with list_projects. For a distinct delegated task, use send_chat_message with the target project, new_thread=true and the context the receiving agent needs. Keep the machine, project and returned thread_id. Pass that exact ID as thread for follow-ups on the same task.
>
> Follow delegated work with get_chat_thread and wait=true. Check open_requests and report any decision that needs the user. Answer only within the authority the user gave you. If still running or waiting_on_background_work after a timeout, continue monitoring as needed. Verify the result in the workspace that produced it. Use show_chat when available and the user wants to see that thread.

#### Guidance to ship with the new capabilities

* Extend the scoped context with machine, original owner, exact caller thread, selected provider option, actual working directory and relevant sharing information. For Git include actual branch and pinned base when available. Derive these from verified bindings. Report unavailable state accurately. Never emit secrets or private configuration paths as a proposed working directory.
* Once supported, describe the Local default and available explicit options factually in MCP schemas. Add the following guidance to the Lead block only. Discover project choices with `list_thread_workspaces`. Normally omit workspace or use `workspace="local"` for Git projects, including implementation tasks. Use `workspace="worktree"` only when isolation is explicitly requested. Local threads share on-disk changes. Coordinate overlapping edits. Use the same thread ID for follow-ups. A new worktree starts at the original checkout's committed HEAD, even when called from another worktree. To continue work already in T, send a follow-up to T. Never use folder, switch_worktree or a branch switch as a substitute for provisioning. For other providers use their advertised choices and sharing description.
* Lead only. Verify delegated work on the right target. A build naming only the original project may test the wrong files. Have the assigned agent verify within its bound workspace and report the check and result. The Lead can request another check in that same thread. Do not assume chat's `thread` argument is accepted by build tools. Opening a thread to steer routing is unnecessary.
* Update list_chat_threads, send_chat_message, get_chat_thread, stop_chat, show_chat and close_chat_thread descriptions together. Explain latest-thread fallback where it actually applies. Explain that show_chat selects both chat and IDE, and closing an active entry does not delete work. Preserve distinct caller defaults for artifact tools. Update `docs/mcp.md` and the Lead decision amendment in `docs/decisions.md` with the shipped behavior.

**Acceptance.** Exercise real JSON-RPC initialize, tools/list and get_agent_instructions for a scoped file agent, an external stdio client with a matching project cwd but no thread, a plugin without build or terminals, a Lead, an external caller and a headless client. Verify consistent defaults, correct tool names, no recursive delegation advice, no UI dependency and no unavailable capability instructions in generated text. Test external and Lead callers in the same cwd. Assert that only the Lead receives the coordination block, including via get_agent_instructions. Test no file, unmodified legacy template and custom content, preserving existing bytes on disk. With T1 in the background, T2 visible and T3 most recently updated, check that T1's context, tool calls and explicitly addressed follow-ups all stay on T1. Cover a timed wait in both working states. Never make tests depend on the developer's personal suggestions file.

## 8. Remote and mobile

Expose option discovery and validation via the remote project service using the same serialized descriptors and forms. The server validates choices and owns plugin instances. Clients can render them without installing the project plugin. The desktop communicates over two existing channels. The host chat stream carries the conversation and binding. The IDE remote stream carries editor and process state. Worktree files stay on the remote machine.

1. In `crates/remote-protocol/src/lib.rs` add `AttachThread { project_path, thread_id }` alongside Attach and bump the remote PROTOCOL. Return the existing Attached workspace ID and send normal workspace updates. If replica initialization requires project metadata, include the mapped path/kind in a dedicated attach result. Keep WatchProjects listing original entries only. Test negotiation with an older peer. Disable unsupported child attachments with a useful upgrade message.
2. In `crates/plugins/remote/src/server/session.rs` handle the new request asynchronously. Verify the owner is open locally, resolve thread from the server's own chat host and confirm exact owner, kind, option and readiness, checking Git registration only for a mapped checkout. Recheck session and owner after awaiting. Register in the existing Attached table without changing the server's active project. Never trust a client-supplied checkout path. Detach must only release this client's attachment.
3. Extend `crates/core/src/plugin/remote.rs` and `crates/plugins/remote/src/{workspace,replica,host,machine}.rs` with a child replica factory and an attach target that preserves parent path and thread ID on reconnect. Keep local frontend IDs separate from remote IDs. Route command, edit, disk, terminal and closed events through existing workspace IDs. Forward a typed thread target for remote tools as well, including `forward.rs` and `tools.rs`. A replica's reported physical path must never replace its parent's saved path. Do not canonicalize a remote path on the viewing computer.
4. Update `crates/remote-client/src/session.rs`, exhaustive request matches, `mobile/rust/src/scripted/machine.rs` and shared chat callers together. Keep the existing Tool request for original projects. Introduce a thread-scoped equivalent carrying the original project path and thread ID separately from tool arguments. Resolve it through the same server-side binding validation as AttachThread. A remote UI operation does not confer an agent role.

### Phone behavior

Android and iPhone use the same agent roles, creation policy and persisted thread binding as desktop. Agents, Git, plugins and MCP instructions run on the connected machine. The phone needs no local Git checkout, MCP listener or desktop window.

* In `mobile/rust/src/phone/project.rs` carry the distinction already available in ProjectScreen into the shared chat creation context. A Lead screen has no project. A project screen supplies the exact remote project path and kind. Today both call chat with only the directory. Preserve the role on the host when creating a conversation. On resume always read the existing thread's role, regardless of which device opened it. Only Lead gets coordination guidance. Its delegated Git threads default to Local. Opening a phone connection must not change the instructions or routing of an external client.
* The phone's project + is a user action, even though it travels over the remote link. On eligible Git projects it proposes a new worktree from the original checkout at +. Put the same Local/worktree draft selector in the phone's existing chat header and keep Back usable. For other providers use the advertised choices. Keep Lead chat-only. An old peer that lacks the required context must clearly expose only supported actions.
* Today `ProjectScreen::count` and the project pages call tools with the original project path. In `mobile/rust/src/tools.rs` and `phone/project/{explorer,search,changes,run}.rs` pass the selected target to Session instead. Include file reads, diff, revert, branch badge, build/run, stop and terminal output. Key cached pages, review versions and pending actions by target. Discard stale polling results after switching. Until a draft is ready or when a binding is unavailable, disable workspace operations instead of falling back to Local.
* Persist the phone's selection by machine and exact owner in `mobile/rust/src/chats.rs`. Update `phone/home/agents.rs` to filter by owner. Opening a desktop thread on the phone reuses its checkout and leaves desktop focus alone. Restore after reconnect using the durable thread ID. Never replay a send, revert or run on reconnect.
* Test in `mobile/rust/src/phone/tests.rs` with the scripted remote. Create a Lead delegation, create a project thread via +, switch a draft to Local, reopen a desktop worktree on the phone and verify that Changes and Run use that worktree while desktop shows another. Simulate a disconnect and an old server. Verify role-specific instructions on the connected machine for threads started from both devices.

## 9. Delivery sequence for the implementer

Keep each step compiling and tested. Wire the visible isolated + only once default tool routing is safe. Use temporary repositories, an isolated chat home and mock harnesses. Never exercise provisioning in the developer's checkout.

| Step | Deliverable | Exit check |
| --- | --- | --- |
| 0 | Plugin contract, optional build, capability discovery and test plugin | New options work without shared dispatch changes. The binary builds without the optional plugin. |
| 1 | Protocol types, scoped queries, origin persistence, Git inspection and prepare helpers | Old data loads. Real Git fixtures pin the original branch and OID. |
| 2 | Host creation, actor gate, request deduplication, connect and chat adapter | Fake harness records W as cwd. Concurrent prepares make one checkout. Restart recovers. |
| 3 | Engine child registry, lazy load, selection, persistence, activity and close guards | Two child models and original coexist. Switching retains dirty buffers and running terminal. |
| 4 | Headless MCP resolution, role-aware guidance and explicit new-thread API | T builds and edits in W while U is selected. Handshake before first UI event works. |
| 5 | Remote protocol, server attach, replicas, reconnect, mobile compatibility | Two clients can attach different threads without changing server focus. |
| 6 | Shell coordinator, title-bar switcher, chat creation policy, pending/error layout and project rows | Entire section 1 scenario works through every navigation entry point. |
| 7 | End-to-end regressions and docs | Run matrix below. Update architecture, decisions D-30/D-32 by follow-up entries, user guide, MCP, mobile and agent-chat integration docs to match shipped behavior. |

### Required tests

* **Plugin independence.** Test an empty registry, a provider missing at restart, the test-only plugin and the optional server plugin. Two independent threads with the same path must have distinct tabs and cancellation targets. Verify no Git calls for these providers even inside a repository. Test remote use without a local plugin, missing provider on the server, no credential leakage and no accidental fallback.
* **Pinning.** Original on develop, origin/main elsewhere, T1 advances its own branch. Press + from T1, move original to release and advance develop before first send. Assert T2 HEAD equals the captured develop OID. A later T3 starts on release. Repeat with original itself a linked worktree. Compare original HEAD, staged diff, unstaged diff and untracked file contents around provisioning.
* **Paths.** Root folder, nested folder, nested .sln/.slnx, two solutions sharing a folder, spaces and Unicode, branch containing slashes, symlink escape, file missing at pinned commit, unrelated repository at W, detached HEAD, unborn branch, non-Git, missing Git executable and no write permission. Verify D-30 folder overrides, SQL server and Lead remain usable.
* **Host integrity.** Draft dismissal creates no Git objects or directory. Concurrent Open IDE and first send, duplicate request ID, racing clients, failed Git, missing pinned object, process interruption between add and commit, reconnect after lost reply, deleted checkout and conflicting generated branch. Verify no harness starts on a failed prepare, no duplicate prompt on event replay, and draft text survives. Verify checkpoint contents come from W.
* **Draft destination.** Press + on develop at A, type text, attach a file and switch the original to release. Check that the dropdown distinguishes the two bases. Toggle Local → Worktree → Local and send. Assert the same thread ID, intact draft and settings, original cwd on release, no checkout created and no branch switched by the app. Repeat ending in Worktree and verify the displayed name, original pinned A, matching IDE and MCP paths. Race selection with prepare and verify a single consistent destination.
* **Title bar.** Verify the exact order and right alignment above, no duplicate title or switcher in project chat, live rename, zero and many dots, long titles, narrow windows, hidden panels, list navigation, draft, keyboard focus, popup bounds and window dragging. Check Lead and phone headers remain unchanged.
* **UI isolation.** Same file name with distinct content in original, T1 and T2. Switch rapidly A → B → A with delayed B response, reorder or close parent while loading, toggle chat, use dots and chat history, open a turn diff, run a chat command, edit and stage in one child. Check Changes, branch, Explorer, tabs, cursor, terminal output, build, debugger and unread badges. No status bleed. Run a process in one checkout while switching. Parallel apps can still contend for ports.
* **Durability.** Old state without the new fields, more than 200 threads, same path on two machines, restart with hidden chat, restoration of saved child tabs, missing host, missing W, canceled close, dirty child on quit and no duplicate saved projects. Verify closing a thread does not delete work.
* **Standalone IDE regression gate.** With chat hidden, no threads and the host unavailable, open project A. Simulate an external edit to a file, check editor reload, Changes and preservation of unsaved edits. Use F5 and stop manually. Repeat via HTTP and plain stdio with initialize → tools/list → list_projects → open_file at a line → build → start → get_terminal_output → stop. Check the original executable and output, unchanged chat visibility, zero new threads/worktrees and no chat dependency. Then enable chat and select project B or a child of A. Confirm stdio from A still builds A and HTTP explicitly naming A does too. Confirm open_file on A reveals A while a background build alone leaves the selection unchanged. Test a workspace with no Git repository as well.
* **Lead and external defaults.** Run each case as Lead and as an external MCP client. Show T2 on a worktree while the original is on develop with an uncommitted file. Verify a default status or build targets the original. Delegate with new_thread=true and no workspace, then explicitly with local. Both see the original file, leave focus unchanged and create no Git branch or checkout. Explicit worktree creates a separate checkout at develop HEAD. Follow-ups still reach it. Verify the user-facing + still proposes a new worktree. Repeat against a remote project.
* **MCP.** Start headless with cold caches. First call from T1 precedes GUI subscription. Interleave T1 and T2 on identical relative files, Git status, terminal creation, plugin operations and waits. Check physical outputs and unchanged selection. Test missing owner, mismatched cwd, explicit targets, caller defaults, Lead and legacy elsewhere. Test tools/list as well as tools/call.
* **Remote.** Attach both children, edit, drop transport, reconnect with new server workspace IDs, receive stale events, close one client, observe the other. Assert original project count remains one, mobile chat still works and unsupported peers give errors without local fallback.

Suggested checks from the repository root after implementation

```sh
cargo check --locked -p code-code --no-default-features
cargo tree --locked -p code-code --no-default-features -e normal
cargo test --locked -p code-code-sql-plugin
cargo test --locked -p loft-protocol -p agent-chat-core -p agent-chat-host -p agent-chat-connect
cargo test --locked -p code-code-core -p code-code-chat -p code-code-mcp
cargo test --locked -p agent-chat-ui -p code-code-gui -p code-code-remote-protocol -p code-code-remote -p code-code-remote-client -p code-code-mobile
cargo test --locked --workspace --no-fail-fast
git diff --check
```

Update Cargo.lock deliberately first if changing workspace dependency edges. Run environment-dependent SSH and interactive GUI checks separately and report any skipped cases. Provide evidence for the original-branch test, background MCP routing and the paired UI switch in the implementation handoff. Leave post-completion product decisions open.
