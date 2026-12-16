# Mobile review after the first implementation

Use the [implementation guide](implementation.md) for the seven fixes, their dependencies and acceptance tests. The [diagnostic patch](follow-up-tests.patch) reproduces the failures on the reviewed commit.

Reviewed `beab77c..55d52ad`. **Hold the merge for the Revert and transport findings below.** The phone now filters the selection and checks the connection, but the desktop can still discard edits outside the confirmation. A request can also reach the desktop after its deadline. I reproduced both behaviors.

The intended sign-in flow uses a username and password. Leave authentication unchanged during this pass.

Keep the small [touch-kit](../../crates/touch-kit/src/lib.rs) extraction. The phone and the chat model sheet use it, and callers still own navigation, colors and actions. The shared Git tree and icon catalog also remove real duplication. Extend these modules when another screen needs a control. No broader Android UI library is needed for the fixes below.

## P1 · Prevent data loss in Revert

The first three cases were reproduced through a local `code-code serve` and `--remote-stdio` relay in a disposable Git repository. The Git behavior predates this commit. It defeats the guarantee the new confirmation needs to make.

| What the user selects | Reproduction and observed outcome | Required behavior |
| --- | --- | --- |
| Only `[id].tsx` | Commit `[id].tsx` and `i.tsx`, then edit both. Reverting the bracketed path restored **both** files. | Only the exact selected file changes, including in the index. |
| Only `moved.txt` | Stage a rename from `old.txt` to `moved.txt`. Create new untracked content at `old.txt`. Reverting the rename silently overwrote the new file at the hidden path. | Disclose both paths. Reject a conflicting rename before changing either path. |
| A previously listed file | Open the confirmation, edit the file on desktop, then confirm on the same connection. The newer edit disappeared. | Reject the stale confirmation, refresh the list and require a new decision. |

1. **Use literal Git paths.** In [the core Git implementation](../../crates/core/src/git.rs#L242), `--` ends option parsing but leaves path pattern matching enabled. Use Git's global `--literal-pathspecs` for both `restore` and `rm --cached`. I verified that literal restore preserved `i.tsx`. Cover the staged and unstaged cases.
2. **Validate the full set of affected paths.** [The Git helper](../../crates/core/src/git.rs#L234) restores a rename's original path as well as its destination. [The server](../../crates/mcp/src/handlers/git.rs#L39) omits that original path from the listing. Return both, include both in the [phone confirmation](../../mobile/rust/src/phone/project/changes.rs#L144), and reject collisions. Validate the entire batch before the first write. Include a test where a conflict is last in a batch.
3. **Bind confirmation to file state.** The [phone request](../../mobile/rust/src/tools.rs#L178) sends only paths. [The server](../../crates/mcp/src/handlers/git.rs#L51) resolves them against the latest changes. Return a per-change version from the server that reflects HEAD, index, working-tree contents and relevant rename paths. Send the versions the user reviewed and validate them at execution. If the server cannot enforce this, disable the guarded operation on that server. A path and change kind alone cannot distinguish consecutive edits.

## P1 · Prevent late dispatch of expired requests

[The request timeout](../../crates/remote-client/src/session.rs#L228) drops the waiter, which [removes its answer slot](../../crates/remote-client/src/session.rs#L181). The outgoing queue still contains a JSON value that [the writer](../../crates/remote-client/src/session.rs#L396) sends without checking the request's lifetime.

I blocked the writer behind a 200,000-byte chat frame on a 64 KiB duplex stream. I queued `revert_git_changes`, waited for the actual 120-second tool deadline, then let the peer read. It received the expired Revert request. No real files were attached to this transport test.

Queue an envelope with the request ID, deadline and cancellation state. Make the transition from queued to writing explicit. Skip expired or canceled work before the first write. Once writing starts, the remote outcome may be unknown. Report that state and refresh before retrying. Never replay a mutation automatically. If a partial write stalls, retire the transport before sending anything else on it.

**Acceptance** — A blocked writer that resumes after the deadline sends no expired request. A lost response after dispatch results in one request and an explicit reconciliation step.

## P2 · Finish session cleanup and user-facing safeguards

| Finding | Evidence | Recommended change and acceptance check |
| --- | --- | --- |
| Session shutdown can still block | [The writer](../../crates/remote-client/src/session.rs#L404) cancels a send and then awaits `frames.close()`, which tries to flush the buffered frame. With the peer stalled, the outgoing receiver stayed live after `Event::Ended`. | On forced shutdown drop the transport without flushing. Bound any separate graceful drain. Verify the writer exits and blocked senders wake even when the peer never reads. |
| Canceled chat opens leave remote resources behind | [Response routing](../../crates/remote-client/src/session.rs#L312) ignores a successful `OpenChat` after the waiter disappears. I received no `CloseChat` for a late success. The [server retains the chat](../../crates/plugins/remote/src/server/session.rs#L302) until close or disconnect. | Close a late, unclaimed chat even if it sends no frames. Cover cancellation after route insertion too. Ensure cleanup survives a full outbound queue. |
| Double taps issue two project opens | [Browse](../../mobile/rust/src/phone/browse.rs#L64) replaces the UI task, while [Machine::change](../../mobile/rust/src/machine.rs#L308) lets the first mutation run. Two taps during a 300 ms delay yielded two requests. | Give opening its own pending state. Guard the handler and disable conflicting actions until completion. Verify a double tap produces one request and one navigation. |

## Verification

The selected Linux suites passed **495 existing tests**, including five opt-in integration tests. Two tests requiring PostgreSQL and SQL Server remained ignored. Both app and preview entry points are tracked. `cargo check --locked -p code-code-mobile --features preview --bins` passed.

The Android arm64 dependency graph excludes the scripted host and project plugins and enables only `clipboard` on `gpui-mobile`. The existing debug APK contained one native library, `lib/arm64-v8a/libcode_code_android.so` (92,204,536 bytes). I inspected that APK and did not rebuild it or run Android, iOS, Windows or macOS.

The [follow-up diagnostic patch](follow-up-tests.patch) targets `55d52ad`. Apply it once in a disposable copy with the patch available at the path below. The original review patches target the older commit.

```sh
git apply --check docs/mobile-review/follow-up-tests.patch
git apply docs/mobile-review/follow-up-tests.patch
cargo test --locked -p code-code-mobile -p code-code-remote-client --lib --no-fail-fast -- probe_review_
```

I ran the patched test sources in a separate copy. **Seven tests failed** on the cases above. The eighth, `probe_review_password_to_chat`, passed and checks that GPUI switches from password to composer input. The fast timeout test cancels the caller after 100 ms. I also ran a separate test that waited the full 120 seconds. Before adopting these tests in CI, replace the scripted delay and short timing checks with controlled synchronization, and put the Git cases in the core suite.

## Remaining work before distribution

- Keep the [Android lifecycle workaround](../../mobile/android/src/lib.rs#L21) visible in the plan. The Activity still calls `std::process::exit(0)` even on failure. Verify recreation with a draft, Back, rotation, backgrounding, a pending approval and attachment import on a device before replacing it. Android CI is still open.
- Complete the memory limits. [Chat routing](../../crates/remote-client/src/session.rs#L326) drops a single frame above 64 MiB even with no backlog, while [the host protocol](../../crates/agent-chat/protocol/src/lib.rs#L44) allows 256 MiB. The outgoing limit counts messages, and [the outline](../../crates/agent-chat/core/src/item_pages.rs#L133) still clones full work items. Page large content, budget queued bytes and surface a useful size error. Test a large snapshot with a second active chat.
- The new [mobile plan](../mobile.md#review-of-16-december-2026) links to this temporary review folder. Make that reference plain text before deleting the folder, and update the assertion that abandoned requests leave nothing behind.
