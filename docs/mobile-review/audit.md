# Mobile review of `63e4094`

**Hold the merge.** Claude fixed the seven original reproductions from `55d52ad` and added meaningful regression tests. Several acceptance criteria in the [implementation guide](implementation.md) remain open. The most serious are in Revert. I reproduced loss of unselected files and of an edit made after batch validation. The documentation check also fails under the repository's CI settings.

Work in the existing modules. Keep authentication out of scope. The Android changes in this commit are documentation and doctest edits. The fixes below need no new Android dependency or UI framework.

## Plan compliance

| Point | Verified in the commit | Remaining work |
| --- | --- | --- |
| 1. Literal Git paths | Brackets, leading dashes and staged siblings pass. Failed HEAD resolution no longer authorizes deletion in the tested case. | A and B. Reject directory replacements, ambiguous records and paths that cannot round-trip. |
| 2. Renames | A re-created original and a dangling symlink block the entire batch. Normal renames work. The phone names both paths. | C. An edited destination can leave a half-reverted rename. |
| 3. Versions | A real server rejected stale disk, index and HEAD states. The phone froze the selection and sent zero mutations to a simulated older server. | D. Revalidate after intervening writes and prevent competing refreshes. |
| 4. Expired requests | The writer skips canceled and expired queued work. A lost reply after dispatch yields `OutcomeUnknown`. | E. Bound the total time spent writing a claimed frame. |
| 5. Shutdown | Forced close now drops a blocked writer and wakes producers. | F. Make `Ended` the last event even with an update ready. |
| 6. Unclaimed chats | Late success, unread replies, queue pressure, immediate chat end and ordinary chat delivery pass. | No blocking gap found in the phone flow. Keep these tests. |
| 7. Project opening | Synchronous guards prevent double taps. Back, retry and ordinary reconnect tests pass. | G. Match the exact project after losing an answer. |

## A · P1 · Reject file and directory collisions before any write

I replaced a tracked file `a` with a directory containing ignored `a/notes`. Asking the versioned API to restore `a` deleted the notes and returned success. The staged variant also removed the child's index entry. In the reverse case, restoring `a/f` deleted the new untracked file `a` blocking its parent directory.

[Preparation](../../crates/core/src/git/revert.rs#L150) compares selected names only. [Index lookup](../../crates/core/src/git/revert.rs#L299) discards descendants. [Disk inspection](../../crates/core/src/git/revert.rs#L237) hashes a directory as a constant and treats a blocked parent as absence. A literal Git path can still replace a whole subtree.

- Validate every affected path, including both ends of a rename, during listing and again during batch preparation. Walk existing parents from the repository root with `symlink_metadata`. Refuse a non-directory or symlink ancestor. Refuse a directory or unsupported file type at the leaf. A symlink at the leaf can be handled as a link.
- Check the index for conflicting ancestors and descendants, including entries absent from disk. Retain these records for collision checks. Preserve the exact lookup for HEAD blobs. A sorted path index with component boundaries can serve both checks.
- Return `revert_unavailable` for unsafe entries. Enforce the same checks for legacy paths and desktop callers. A conflict at the end of a batch must preserve earlier files, index entries and ignored content.

## B · P1 · Require one lossless path match

[Git output](../../crates/core/src/git.rs#L62) passes through `from_utf8_lossy`. On Linux an untracked filename containing byte `ff` became the name of a different, ignored file containing the Unicode replacement character. The versioned operation deleted the ignored file. Separately, staging a deletion and then recreating the file produced two status records. [The first match](../../crates/core/src/git/revert.rs#L128) let a single submitted record overwrite the replacement. The phone normally collects both identical names, which the handler rejects. A direct caller can submit one.

- Parse NUL-delimited Git records as bytes, preserving rename pairs. Convert each path strictly before exposing it as an actionable string. Keep valid entries browsable. When a path cannot be represented, leave it unavailable and prevent lossy aliases from authorizing a write. Apply the same rule to the worktree root and index/tree paths.
- Index changes by repository-relative path. Require exactly one match, rejecting ambiguity before comparing versions. Apply this rule to [legacy resolution](../../crates/mcp/src/handlers/git.rs#L125) too. On Unix a backslash is a valid filename character. Limit separator conversion to Windows.

## C · P2 · Prepare a rename as one operation

After `git mv old new` I edited `new` again, then reviewed that exact state. [The writer](../../crates/core/src/git/revert.rs#L191) restored `old` before `rm --cached` refused the edited destination. Both names remained staged. The error accurately names the first write, but the conflict was predictable.

Keep the two names together in the prepared operation. For a tracked original and staged destination, I verified this single Git invocation in a disposable repository with an edited destination.

```sh
git --literal-pathspecs restore --source="$validated_head" --staged --worktree -- "$old" "$new"
```

Require the path and version checks first. Handle staged additions with a later edit similarly when a baseline commit exists. Keep a separate path for untracked files and unborn HEAD. If the operation cannot be supported safely, reject it in preflight. Avoid a blanket force flag. Test both a successful revert and an unsupported batch that must remain untouched.

## D · P1 · Recheck each logical change when writing it

[Version checking](../../crates/core/src/git/revert.rs#L144) runs once. [The write loop](../../crates/core/src/git/revert.rs#L78) receives only paths and commit IDs. A test Git filter saved fresh contents to `last` while restoring `first`. The app overwrote the fresh contents and returned success. The process mutex cannot prevent external saves.

1. Keep whole-batch preflight. Carry the expected version, full change and affected paths into each operation. Serialize overlapping app writes per worktree. The current global lock also blocks unrelated repositories.
2. Before each destructive operation, recheck the baseline, relevant index entries, disk contents and path safety against the reviewed state. Check both names together for a rename. Keep using the validated commit ID. A later mismatch must stop further writes and identify the stale path and already completed operations. External edits can still race a final filesystem call. Avoid promising transactionality.
3. Keep the existing refresh on error. By inspection, [load](../../mobile/rust/src/phone/project/changes.rs#L121) can start another read from Refresh or tab re-entry during a mutation, even though [revert](../../mobile/rust/src/phone/project/changes.rs#L194) cancels the previous read. Defer these reads until completion or reject stale results by generation. Test by holding a refresh response until after the mutation returns. This UI race is a source review finding, separate from the reproduced write race.

## E · P2 · Give each frame an absolute write deadline

[The write loop](../../crates/remote-client/src/session.rs#L651) starts a new 180-second timer for each write and another for flush. Reading one byte every 90 seconds kept a partial tool request alive for six minutes of simulated time. The caller had already received `OutcomeUnknown`. The queued-request cancellation fix works, but this frame still blocks later work and chat cleanup.

Carry the request's absolute deadline past [the claim](../../crates/remote-client/src/session.rs#L632). Bound the entire write and flush with one `timeout_at`. Give control and chat frames a total budget from the start of their write. Keep forced shutdown first in the select. If a claimed frame cannot finish in time, end the transport through `Shared::end`. Preserve the unknown outcome and never replay the request. Retain the test where a caller disappears during a write that can still finish on time.

## F · P2 · Publish project updates and termination in order

With a project update buffered during close, the event receiver observed `Ended` followed by `Projects([])`. [The reader](../../crates/remote-client/src/session.rs#L679) can take the ready frame and [publish it](../../crates/remote-client/src/session.rs#L699) after [termination](../../crates/remote-client/src/session.rs#L549).

Route project events through a synchronous helper on `Shared`. Check `routes.ended` and send the event while holding the same mutex used to mark termination. Once termination wins, suppress later publications. Continue dropping guards outside the lock. Prefer cancellation in the reader too. Priority alone leaves a race between decoding and sending. Assert one `Ended` and no subsequent event through channel closure.

## G · P2 · Reconcile a lost Open reply by project identity

[Browse recovery](../../mobile/rust/src/phone/browse.rs#L128) accepts the first matching project path **or** containing directory. With both `web/package.json` and `web` in the fixture, opening the folder and losing the reply navigated to the file project. The server [distinguishes the project path from its folder](../../crates/core/src/ide/entries.rs#L17). A solution file and its containing folder can share that directory.

Match the requested project path against `RemoteProjectInfo.path`. Never infer identity from `dir` alone. Where canonicalization is needed, resolve it on the machine that owns the paths. If no unique match exists, preserve the uncertainty, show the refreshed listing and allow an explicit retry. Test both list orders and the case where only the file project exists. Preserve the one-request guard and Back behavior.

## H · CI · Repair the documentation build

The doctests now pass. The [CI workflow](../../.github/workflows/checks.yml#L14) also treats rustdoc warnings as errors. I counted 29 warnings in the ordinary build, including 3 in the phone crate, 25 in vendored GPUI and 1 in the Android entry point. The strict build failed at the phone crate. These documentation issues predate the latest changes.

Apply [rustdoc.patch](rustdoc.patch) to fix the link targets, distinguish functions from modules, format private and platform-specific names as code, and escape the placeholder in Browse. It records the vendor edits in `VENDORED.md`. The strict workspace documentation build passed with this patch alone in a separate copy. Keep the existing CI warning policy.

## Reproduce and verify

I reviewed `55d52ad..63e4094` on Linux. On the unmodified commit, **634 workspace tests passed, 103 were ignored**. This includes the real phone-client integration tests. Workspace check, Clippy, preview binary check and diff whitespace check passed. I did not rebuild the APK, run on a device or test Windows, macOS or iOS. The [pre-distribution work](../mobile.md#L228) remains separate.

Use the two patches below on a disposable copy of `63e4094` with this review folder available. Both are unapplied in the working tree. The earlier diagnostic patches target older commits.

```sh
git apply --check docs/mobile-review/audit-tests.patch docs/mobile-review/rustdoc.patch
git apply docs/mobile-review/audit-tests.patch
cargo test --locked --no-fail-fast -p code-code-core -p code-code-remote-client -p code-code-mobile --lib -- audit_
```

I ran the [12 diagnostic tests](audit-tests.patch) in an isolated source copy with distinct Cargo package names. **10 failed and 2 passed.** Seven failures cover Git, two cover sessions and one covers recovery after a lost Open reply. The passing controls preserve a staged replacement and verify zero destructive requests to an older server. The tests use temporary repositories, Tokio's paused clock and the scripted phone. The terminal event test repeats a race with both inputs ready.

After addressing A through G, keep the regression coverage in the owning crates. Apply H separately. Run the diagnostics again and require all 12 to pass, then run the checks below.

```sh
git apply docs/mobile-review/rustdoc.patch
cargo check --locked --workspace --all-targets
cargo check --locked -p code-code-mobile --features preview --bins
cargo test --locked --workspace --no-fail-fast
cargo clippy --locked --workspace --all-targets
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --exclude agent-chat-core
```

Update the [mobile plan](../mobile.md#L145) with the resulting behavior, including the limits of multi-file Revert. Remove its [temporary review reference](../mobile.md#L110) before deleting this folder.
