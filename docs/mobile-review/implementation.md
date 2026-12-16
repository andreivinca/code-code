# Mobile implementation guide for Opus

Implement the seven fixes below against `55d52ad`. Read the [reproduction evidence](follow-up.md) first. Preserve the username and password flow. Leave authentication, shared UI and Android dependencies unchanged in these fixes.

## Work order

| Pass | Issues | Deliverable |
| --- | --- | --- |
| A | [1](#1-treat-git-paths-literally), [2](#2-protect-both-sides-of-a-rename) | A single Git implementation that validates a whole batch before writing and limits changes to the intended files. |
| B | [3](#3-reject-stale-revert-confirmations) | The phone submits exactly the file versions the user reviewed. The desktop checks them before writing. |
| C | [5](#5-stop-a-blocked-writer), [4](#4-discard-expired-requests-before-dispatch), [6](#6-release-unclaimed-chats) | Forced shutdown works before it is used to handle incomplete writes. Expired work and abandoned chats are cleaned up. |
| D | [7](#7-allow-one-project-open-at-a-time) | One project open per user action, with recovery after failure. |

Keep the passes independently testable. The proposed field and type names below are examples. The behaviors and acceptance tests define completion.

## 1. Treat Git paths literally

**Failure** — Selecting `[id].tsx` also restored `i.tsx`. Git interpreted the brackets as a pattern. The phone sent the intended selection.

1. In [`crates/core/src/git.rs`](../../crates/core/src/git.rs#L242), update both invocations in `revert_path`. Pass `--literal-pathspecs` as a global Git option before the subcommand. Keep `--` before the path. Pass each argument separately through the existing command helper.

   ```text
   git -C <root> --literal-pathspecs restore --source=<validated-head> --staged --worktree -- <relative-path>
   git -C <root> --literal-pathspecs rm --cached --quiet --ignore-unmatch -- <relative-path>
   ```

2. Resolve requested names against the repository's current change list. Use the exact repository-relative spelling from Git. Reject ambiguous matches and directory replacements. Keep the existing distinction between restoring a tracked file and removing an added file.
3. Before deleting, establish that the path is absent from the baseline tree. The current `cat-file` check treats any error as absence. Use a successful literal tree lookup with an exact result check, handle a repository with no commits explicitly, and abort on a failed lookup. An unreadable repository must never authorize deletion.

**Prove it** — Port `probe_review_literal_path` to the real repository tests in core. Edit both files, stage one version and make another working-tree edit. Assert both the index blob and the bytes on disk for `i.tsx` survive. Repeat with a staged addition to exercise `rm --cached`. Cover a leading dash and an ordinary filename.

## 2. Protect both sides of a rename

**Failure** — A staged `old.txt → moved.txt` followed by a new `old.txt` appears as two changes. Reverting just the rename overwrote the new file.

1. In [core Git](../../crates/core/src/git.rs#L234), introduce one batch preparation function shared by the single-file `git::revert` entry point and [`Workspace::revert_git_changes`](../../crates/core/src/workspace/command.rs#L496). Replace the current loop that validates and writes one change at a time. Prepare every operation first, then execute the prepared operations.
2. For each requested change, resolve the current Git record and compare its path, kind and original path with the reviewed record. Expand `Change.original` when present. A copy with no original has only a destination. Derive the affected paths on the server. Reject duplicate or overlapping operations, missing records and changed rename pairs before the first write.
3. For a rename, check whether the original path has independently reappeared. Check the index and use `symlink_metadata` for the working tree so a dangling symlink also counts as occupied. Treat errors other than absence as failures. Refuse an occupied original even when it is hidden or ignored. Preserve both files and identify the conflicting path. A normal rename with a vacant original must still revert successfully.
4. Expose `original_relative_path` in [the listing](../../crates/mcp/src/handlers/git.rs#L35) and [the mobile change model](../../mobile/rust/src/tools.rs#L23). In [`revert_detail`](../../mobile/rust/src/phone/project/changes.rs#L327), describe both effects, for example “Restore old.txt and remove moved.txt.” Keep the selection from `kept`. Never silently add a filtered sibling. Make the full affected list inspectable when the summary is truncated.

**Prove it** — Port `probe_review_rename_does_not_overwrite_new_work` into core. Add a batch with a valid change first and the conflicting rename last. Verify every file and index entry remains unchanged. Also test a normal rename, a staged replacement and a dangling symlink where supported.

## 3. Reject stale Revert confirmations

**Failure** — The session is still valid when another editor changes a file. The current request contains only paths, so the server discards the latest contents. Preserve the session comparison in [`Machine::change`](../../mobile/rust/src/machine.rs#L308) as an independent check.

### Return an opaque version with each change

Add an opt-in `include_revert_versions` flag to `get_git_changes`. Compute versions in the repository process, off the UI thread, when producing the listing. Return `revert_version` alongside the existing fields. Use the same version function during execution. An example change is shown below.

```json
{
  "path": "/work/api/src/moved.txt",
  "relative_path": "src/moved.txt",
  "original_relative_path": "src/old.txt",
  "kind": "renamed",
  "revert_version": "v1:opaque-value-from-server"
}
```

- Use the existing `sha2` dependency in core. Hash a versioned, unambiguous encoding of the worktree identity, resolved HEAD or explicit unborn state, relative path, change kind and original path. Include the index entries with mode, stage and object ID, plus the working-tree state of **both** affected paths.
- Distinguish missing files, regular files and symlinks. Stream file contents into the digest and hash link targets without following them. Include relevant mode bits. Timestamp and length alone miss same-size edits. Read HEAD and index metadata in batches. Avoid a Git process per file.
- If an entry cannot be read consistently, omit its version and explain why it cannot be reverted. Leave browsing available. Preserve the cheap names-only path for consumers that did not request versions.

### Carry the original selection to the writer

1. Update [the tool schemas](../../crates/mcp/src/tools/definitions.rs#L669), [handlers](../../crates/mcp/src/handlers/git.rs#L17), [MCP reference](../mcp.md#L164), [mobile bindings](../../mobile/rust/src/tools.rs#L172) and [scripted machine](../../mobile/rust/src/scripted/machine.rs#L302) together. Accept exactly one of the legacy `paths` array or a nonempty `reviewed_changes` array. Validate the entire input, including element types and duplicates. Reject malformed or mixed requests.
2. In [`confirm_revert`](../../mobile/rust/src/phone/project/changes.rs#L144), freeze the filtered targets, their versions and the session when opening the dialog. Use that same collection for the text and the request. Never refresh the token behind an open dialog. If any selected item lacks a supported version, explain that the user must refresh or update the server. Keep the entire selection intact.
3. The phone sends the guarded form alone. An old handler requires `paths` and will reject this request even if it ignores unknown fields. Never automatically fall back to a path-only call.

   ```json
   {
     "project": "/work/api",
     "reviewed_changes": [
       { "relative_path": "src/moved.txt", "revert_version": "v1:opaque-value-from-server" }
     ]
   }
   ```

4. Route both forms through the batch validator from issue 2. For the guarded form, pass the supplied versions all the way to the core write operation. A local workspace method can call the shared background implementation with expected versions. [Remote tool forwarding](../../crates/mcp/src/handlers/mod.rs#L260) already passes JSON arguments to the controlling machine. This preserves the existing serialized workspace command. If changing a serialized command or reply instead, follow [the protocol version rule](../../crates/remote-protocol/src/lib.rs#L283).
5. Serialize overlapping app reverts per worktree. Inside the same background operation, resolve the current repository, recompute all selected versions and check every target before the first mutation. Use the validated commit ID for restores. Recheck immediately before a destructive write when there is a gap. External editors do not participate in an app lock. Preflight catches stale confirmations but cannot make a multi-file Git operation atomic against external writes or I/O errors.
6. On mismatch, preserve all files, name the stale path, refresh and require a new confirmation. On a partial execution error, report the affected paths and refresh. Never retry automatically. On success return a fresh versioned listing. In [`ChangesView`](../../mobile/rust/src/phone/project/changes.rs#L168), invalidate older pending reads when a mutation starts and keep the error visible even when the refreshed list is empty.

**Prove it** — Adapt `probe_review_same_connection_change` to wait for the rejection and refreshed UI. In [`tests/phone_client.rs`](../../tests/phone_client.rs) use a disposable Git repository and the real server. Exercise a same-size edit, an index-only change, a HEAD change, an untracked replacement, a stale final item in a batch and an unchanged successful selection. Verify an unrelated working-tree edit does not invalidate a selected file. Test an older server returning no versions and assert zero destructive requests.

## 4. Discard expired requests before dispatch

**Failure** — [`Waiting::drop`](../../crates/remote-client/src/session.rs#L181) removes the reply slot. The writer still owns an anonymous JSON value and can send it after the 120-second deadline.

1. In [`Session::ask` and `ask_now`](../../crates/remote-client/src/session.rs#L228), create one absolute Tokio deadline before acquiring a permit. Carry it through permit acquisition, enqueue, writing and waiting for the reply. Keep the 32-request limit. Give queued requests an ID and a shared dispatch state. Keep chat frames and control messages distinct from requests. Preserve the wire format.
2. Use a single synchronized decision for cancellation and writer ownership. For example, share an atomic phase between the waiting guard and the queued request. Dropping or timing out the caller attempts `Queued → Canceled` and always removes the waiter. The writer can claim only `Queued → Writing`. Never hold the routes mutex across an await.
3. Have the [writer](../../crates/remote-client/src/session.rs#L392) reject canceled and expired entries before expensive work. Finish encoding before the final deadline check and claim, then start the write immediately. Reuse the [protocol codec](../../crates/remote-protocol/src/codec.rs#L69). A deadline must also be checked by the writer if the caller's timer has not run yet.
4. Once claimed, assume bytes may have left the process. Complete the frame under a bounded deadline or end the session using issue 5. Never start another frame on a stream with a partially written message. The caller dropping a waiter must not interrupt a frame and then reuse the stream.

| State when the operation ends | Caller behavior |
| --- | --- |
| Canceled or expired before the writer claimed it | Report that it was not sent. Release the permit and waiter. |
| Writing started or finished, but no definitive reply arrived | Return a distinct “outcome unknown” error. Refresh Changes, Run status or the project list as applicable. Require a deliberate user action before another attempt. |
| A definitive server reply arrived | Deliver it exactly once and release the waiter. |

**Prove it** — Replace the short timeout in `probe_review_timed_out_before_dispatch` with a controlled blocked writer and a paused clock, enabling Tokio test utilities for dev builds if needed. Exercise explicit cancellation and the actual tool deadline. After unblocking, send a harmless request as a marker. The peer must see the marker without receiving the expired mutation. Also test cancellation after partial output, a lost reply and continued use after a queued request is skipped.

## 5. Stop a blocked writer

**Failure** — [The final `frames.close().await`](../../crates/remote-client/src/session.rs#L413) can flush pending bytes even after the session has ended. An unread peer can keep the writer and its queue alive.

1. Keep [`Shared::end`](../../crates/remote-client/src/session.rs#L345) idempotent. Record one termination reason, drain waiters and chat routes, cancel both transport tasks and emit one terminal event. Wake callers waiting for capacity or permits, including callers that have no entry in `answers` yet. Avoid dropping cleanup guards under the routes lock.
2. On forced termination, stop accepting work and return from the writer, dropping the receiver, buffered frames and write half. Remove the unconditional flush. Give the stop signal priority when the queue is also ready. Make every blocking write and queue wait observe shutdown. Bound transport writes even for chat frames without an RPC deadline.
3. If a separate graceful drain is needed, give it an explicit deadline and fall back to dropping the transport. Keep forced close, writer failure, peer loss and partial-write timeout on the same immediate shutdown path.

**Prove it** — In `probe_review_close_during_stalled_write`, synchronize on a write returning pending. Keep the peer alive without reading. Close twice. Assert the writer exits, blocked producers wake, pending calls fail, chat readers reach EOF and exactly one `Ended` arrives. Check that shutdown never flushes the rest of the blocked frame.

## 6. Release unclaimed chats

**Failure** — A canceled `OpenChat` can still succeed remotely. [`Shared::answer`](../../crates/remote-client/src/session.rs#L312) currently discards a late success, while [the server](../../crates/plugins/remote/src/server/session.rs#L302) keeps the chat until it receives `CloseChat` or the connection ends.

1. Keep registering the route **before** waking its opener. This preserves delivery of an immediate first frame or `ChatEnded`. If a successful chat answer has no remaining opener, schedule `CloseChat` immediately, even when the server sends no frames.
2. Cover the second race where the caller disappears after route insertion. Put a small ownership guard for the chat ID into the one-shot reply. On failed delivery or an unread reply being dropped, the guard unregisters the route and schedules cleanup. On success transfer ownership to the normal [chat bridge](../../crates/remote-client/src/chat.rs#L25). Ensure one owner performs cleanup. Use a weak reference back to session state to avoid a reference cycle.
3. Keep cleanup nonblocking in both the reader and guard destructor. One option is a bounded control channel consumed by the same writer. Use it for abandoned chats and failed frame delivery. If cleanup cannot be queued, end the session so the server releases its resources. Avoid waiting for another frame, spawning an unbounded task per close or silently dropping a failed `try_send`. Preserve normal chat frame ordering.

**Prove it** — Run `probe_review_late_open_chat`. Also cancel between reply delivery and consumption, fill the data queue, and force a control queue failure. Assert the server releases the chat without sending another frame, the local route disappears and unrelated chats continue when cleanup succeeds. Retain the immediate-`ChatEnded` and normal round-trip tests.

## 7. Allow one project open at a time

**Failure** — [`BrowseScreen::open`](../../mobile/rust/src/phone/browse.rs#L64) starts work before replacing the UI task. Replacing the task discards its result while the first remote operation continues.

1. Separate replaceable directory reads from project opening. A simple implementation adds `Shown::Opening` carrying the pending path and enough information to restore the previous listing. Check that the current state is `Folder` and the session still matches. Enter `Opening` synchronously **before** calling `Machine::change`, then notify the view.
2. Guard both `open` and `list` while opening. Cover “Open this folder”, project-file rows, folder traversal and Up. Render “Opening…” with those actions disabled or temporarily replaced. Leave Back available. A timer or a disabled button alone cannot prevent a second callback before a redraw.
3. On success emit `Ask::Opened` once if the initiating screen is still present. After Back, a late result must never change navigation. On a definitive failure restore the previous listing and show the error. After reconnect, refresh the listing before enabling a new attempt. For an unknown outcome, check the project watch before offering retry.

**Prove it** — Replace the 300 ms delay in `probe_review_double_open` with a fixture gate that holds the first response. Send the second tap without waiting for a button that might now be hidden. Assert one server request and one navigation. Repeat for a project-file row, Up during opening, Back before completion, failure followed by explicit retry and reconnect.

## Verification and handoff

Use the [diagnostic patch](follow-up-tests.patch) once on a disposable copy of `55d52ad` before refactoring. Run from the repository root with the review folder present.

```sh
git apply --check docs/mobile-review/follow-up-tests.patch
git apply docs/mobile-review/follow-up-tests.patch
cargo test --locked -p code-code-mobile -p code-code-remote-client --lib --no-fail-fast -- probe_review_
```

Expect seven reproduced failures and one passing input-mode check on the baseline. Move the durable tests into their owning crates. Adapt tests to changed APIs and UI states while keeping the observable assertions. Leave the patch's artificial delay out of production and permanent tests.

After implementation run the focused suites and the [workspace checks](../../.github/workflows/checks.yml).

```sh
cargo test --locked --no-fail-fast -p code-code-core -p code-code-gui -p code-code-mcp -p code-code-remote-client -p code-code-remote-protocol -p code-code-remote -p code-code-mobile --lib --tests
cargo test --locked -p code-code --test phone_client
cargo check --locked -p code-code-mobile --features preview --bins
cargo test --locked --workspace --no-fail-fast
cargo clippy --locked --workspace --all-targets
```

Record which failure each permanent test covers. Report any remaining limitations, including device checks that were not run. Update [the mobile plan](../mobile.md#review-of-16-december-2026) to describe the actual behavior and remove its link to this temporary folder before deleting the folder. Keep the separate [pre-distribution work](follow-up.md#remaining-work-before-distribution) visible in the plan.
