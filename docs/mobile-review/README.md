# Mobile branch review and implementation handoff

**Start with the [architecture review and implementation plan](architecture.md) for `63e4094`.** It covers project structure, shared controls, library choices and Android workarounds. The [dependency check](check-architecture.py) runs on the current tree. The [two proposed regression tests](architecture-tests.patch) reproduce the project menu and Back issues.

The [functional audit](audit.md) tracks the separate merge blockers, including Revert data loss, with [regression tests](audit-tests.patch) and a [documentation patch](rustdoc.patch). Keep authentication out of scope.

The [implementation guide](implementation.md) and [follow-up review](follow-up.md) cover `55d52ad`. The report and two patches below describe the earlier `beab77c` baseline.

## Historical review of `beab77c`

**Recommendation** — Hold the merge until findings 1–5 are addressed. The most urgent risks are losing edits through Revert and sending a password to a different SSH host on retry. The Android dependency graph is consistent. Start sharing UI with the two existing grouped-row implementations once the behavior is covered by tests.

Reviewed `mobile` at `beab77c` against `main` at `745d0f4` on Linux. Line numbers refer to that snapshot. Recheck each finding against the current branch before editing. The [mobile plan](../mobile.md) describes the intended architecture. Keep the shared chat, the remote protocol and client split, and the scripted machine for tests and previews.

## Implementation order

Make each step independently testable. Keep behavioral fixes separate from UI extraction and changes to the platform fork.

| Order | Work | Acceptance check |
| --- | --- | --- |
| 1 | Restore the build and isolate the server tests (finding 1). | A fresh checkout builds both binaries. The test server and relay use the same temporary state directory and leave user state untouched. |
| 2 | Protect first sign-in and Revert (findings 2–3). | A changed host receives no password. In a disposable project, filter to one file and revert its parent. A hidden sibling survives. Disconnect before confirmation, edit the file, then reconnect. The edit survives and no mutation replays. |
| 3 | Fix session shutdown and routing (finding 4). | Writer loss and invalid replies resolve pending calls with errors. Immediate chat termination produces EOF. Canceled requests release their entries. |
| 4 | Fix Android input (finding 5). | With a software keyboard, Search submits once, a password field requests password input, and the chat composer accepts line breaks. Switching fields updates the keyboard. |
| 5 | Fix machine identity, polling and Run before extending navigation. | Two same-name profiles route images independently. Forget closes the watch. Back stops polling. Out-of-order reads keep the latest selection. A plain folder offers no Start or Stop. |
| 6 | Bound data and make chat actions reflect host support. | Oversized attachments fail before a full allocation. Changing focus during import cannot redirect a paste. Unsupported actions are hidden. The button and slash command open the same picker. |
| 7 | Extract shared controls and isolate Android and preview dependencies. | Both consumers use the same grouped rows. Test desktop and phone layouts. The production Android graph excludes the scripted host, the APK contains only the intended activity library, and preview still works. |

Before distribution, finish device lifecycle testing and the SSH key storage decision described below. Keep any lifecycle prototype separate until it passes the device checks.

## Before merging

Paths beginning with `phone/` and the short `machine.rs` reference are relative to `mobile/rust/src/`. Android bridge files are under `mobile/android/gpui-mobile/src/android/`, with [GpuiInputActivity.java](../../mobile/android/gpui-mobile/src/android/java/dev/gpui/mobile/GpuiInputActivity.java) under its Java package.

### 1. A clean checkout loses both executables

`.gitignore:3` ignores every `bin/` directory, including the two files named by `mobile/rust/Cargo.toml:10–17`. Both `mobile/rust/src/bin/app.rs` and `mobile/rust/src/bin/preview.rs` exist in the original working directory. In a fresh `git archive HEAD`, `cargo test --locked -p code-code-mobile --no-run` failed target resolution for both. Add a narrow exception for `/mobile/rust/src/bin/` and track both files. Verify from a clean checkout. The Android library build alone misses this.

If both files are absent, [the entry point recovery patch](entrypoints.patch) contains the original local sources. Check it with `git apply --check docs/mobile-review/entrypoints.patch` and apply it with `git apply docs/mobile-review/entrypoints.patch` only in that case. Preserve existing local edits. The patch only restores the sources. The ignore rule and tracking still need fixing.

There is a second portability problem. `tests/phone_client.rs:40–45,67–72` assumes XDG environment variables control the endpoint path. `crates/remote-protocol/src/endpoint.rs:63–65` uses dirs 6, whose Windows and macOS implementations return no runtime directory and fall back to Local AppData or Application Support. The tests will wait for a file in the wrong directory. On Windows they also risk writing to the user's real state. Provide an isolated state root that the server and relay both consume on all CI platforms. Until then scope the XDG fixture to supported systems. This is a source review finding. I did not run Windows or macOS.

### 2. First-time SSH enrollment loses the server identity

`crates/remote-client/src/ssh.rs:321–338` knows the host fingerprint, but `PasswordNeeded` carries only a boolean. `mobile/rust/src/machine.rs:186–200` pins the key only after the remote app handshake succeeds. On first enrollment, sign-in redials with no pin, so the endpoint can change between the prompt and the password attempt without triggering the changed-key check. The existing password test preloads a pin.

Carry the verified fingerprint through the authentication challenge. Bind all password attempts to that key and persist trust according to the first-use policy. Treat a failed pin write as actionable. Show the address and both fingerprints when a key changes. The current trust prompt in `phone/machine.rs:100–104` shows neither fingerprint. Test an unpinned first dial, a key change before the password retry, and a failed save. See [OpenSSH host key policy](https://man.openbsd.org/ssh_config#StrictHostKeyChecking).

### 3. Revert can discard work outside the user's selection or after reconnection

* **Selection.** `mobile/rust/src/phone/project/changes.rs:180–218` builds the tree from filtered rows but reconstructs each folder's targets from every change. With only `src/a.rs` shown, reverting `src/` can also delete a hidden untracked `src/b.txt`. The dialog shows a label without the count or paths. Use the filtered node's descendants, or explicitly offer an all-files action with hidden counts. Deriving targets on demand also removes a scan and clone of all matches per rendered folder.
* **Timing.** The same file at line 126 uses `Machine::with_session` (`machine.rs:241–248`). It spawns a task that can wait 30 seconds for a future connection. Closing the page does not cancel it. The desktop resolves the paths against current changes in `crates/mcp/src/handlers/git.rs:51–73`. New edits to those paths can be lost. Start, Stop and Open Project share the waiting behavior.

Allow reads to wait for connectivity. Require a live session at confirmation for mutations, reject stale confirmations when the session changes, and use a server-side version check for destructive changes when possible. Keep a pending state to prevent duplicate taps. A lost response after dispatch means the outcome needs reconciliation.

### 4. A transport failure can leave the phone looking connected

`crates/remote-client/src/session.rs:109–143,193–195,225–276` lets the writer exit silently, ignores queue-send failure and skips undecodable replies. Only reader termination drains pending requests. The handshake timeout stops applying after Welcome. A half-closed transport or a bad response can leave the project watch, tools and chat open requests pending indefinitely.

Give the session one shutdown path for either direction. Fail the affected request on a bad reply or close the session if routing is unreliable. Bound in-flight work and remove canceled waiters. Use request-specific deadlines. The pending chat registration also races immediate `ChatEnded` at lines 180–188 and 253–254. Register the chat route when processing the open response, before waking its caller.

### 5. Android needs a field-aware input bridge

`mobile/android/gpui-mobile/src/android/window.rs:1540–1554` requests the default keyboard for every field. `GpuiInputActivity.java:132–146,300–343` treats it as multiline. Enter commits a newline, and Done maps to Escape in `text_input.rs:104–115`. Search only listens for PressEnter in `mobile/rust/src/phone/project/search.rs:39`. GPUI Base 0.13 strips newlines from single-line text replacements. The existing test dispatches a hardware keystroke instead.

Carry field purpose and submit behavior across the bridge. Use Search for search, password mode for SSH, and multiline for the composer. Masked GPUI inputs already redact reads, but the Java input proxy still receives edits as ordinary text and advertises image content even on password fields. Add a visible Search action and route it and the IME action through one handler. See [Android input types and editor actions](https://developer.android.com/develop/ui/views/touch-and-input/keyboard-input/style).

## Shared components and dependencies

### What to share

Start with one small GPUI Kit component for grouped rows used by the phone and the chat model picker. Let actual reuse drive further additions. Keep Android lifecycle, input and packaging work in the platform adapter.

### Dependency and packaging findings

The Android dependency graph is coherent. Gradle declares two direct AndroidX dependencies. Cargo resolves one version each of GPUI Kit, GPUI, GPUI WGPU, JNI, NDK and android-activity for the arm64 app. Only the optional clipboard feature is enabled on gpui-mobile. The vendor import accounts for 58,585 of 74,533 added lines. Its 18,905 lines of components are exported unconditionally, even though the app renders GPUI Kit controls.

1. **Keep the platform boundary small.** Treat gpui-mobile as a pinned adapter with an explicit patch list and Android CI. Feature-gate unused component modules and keep the fork independently comparable to its upstream revision. The existing local APK includes both a 93,559,752-byte app library and a 1,565,696-byte gpui-mobile library. Both export the activity entry and IME callback. The app library has no dynamic dependency on the latter, and Java loads the app by its manifest name. Stage only the intended shared library and check the package in CI.
2. **Replace the lifecycle workaround deliberately.** `mobile/android/src/lib.rs:16–36` exits the process with code zero even on failure. The stated reason is stale activity-scoped state in process globals. The vendored `src/android/host.rs:1–44,160–188` already exposes an alternative render thread that survives Activity recreation. Prototype it with a real Java surface host. Check Back, attachments, IME, accessibility, rotation and recreation with an active draft before switching. Removing exit alone leaves the original stale-platform problem.
3. **Keep preview code out of normal app builds.** `mobile/rust/src/lib.rs:15` exports the scripted machine unconditionally. The production Cargo graph includes agent-chat-host and its harnesses. Gate the fixture and preview behind a feature plus test dependencies or put them in a dedicated preview package. `mobile/rust/src/assets.rs:8–19` also pulls in four project plugins for SVGs. Share a small icon catalog with desktop. These are build dependencies. Binary size savings need measurement.
4. **Extract only the controls already shared.** `mobile/rust/src/phone/ui.rs:217` and `crates/agent-chat/chat-ui/src/model_picker/sheet.rs:224` both implement rounded row groups. Put a small GPUI Kit library below both consumers, with spacing, typography, touch sizes, grouped rows with configurable separator inset, and labeled icon buttons. Give it data, child elements and callbacks. Keep navigation, project kinds, chat models, SSH, JNI and application-specific colors in the callers. Move the reusable code in two consumers in the same change. A control used only on the phone can stay in `phone/ui`. Share the Git tree builder separately with `crates/gui/src/panels/changes.rs:349`.

## Patterns to fix before adding screens

**Make machine identity and lifetime explicit.** `mobile/rust/src/machine.rs:136` uses the display name for `Where::Linked`. Duplicate names are allowed, and two accounts on the same host default to that same label. The shared chat image registry in `crates/agent-chat/chat-ui/src/host.rs:245–287` uses this string to select the last client registered. Image requests can therefore go to the wrong account. The registry also holds a strong client and has no removal path. A test found a live project watch on the scripted server after Forget removed the profile. Use the profile ID for routing and the name only for presentation. Tear down the session, chat routes, watchers and cached client explicitly on Forget. Test two same-name machines.

**Own async work for as long as it is needed.** `phone/project/menu.rs:17` retains the pages, `phone.rs:298–303` pops only the view, and `phone/project.rs:182` stops Run polling only when switching to another page. After Back, the request count increased from one to two when I advanced the GPUI clock. Make visibility follow the top screen and app activation. Use one in-flight poll at a time. Search and Explorer also start detached loads that apply every response. Give reads a request generation or a cancellable task so an old query or folder cannot replace a newer one. Keep this policy separate from the visual components.

**Honor the server's actual Run contract.** A real folder's `get_status` returned `kind: folder` and no `run` field, consistent with `crates/mcp/src/reports.rs:36–53`. The scripted machine always returns a runnable status. `mobile/rust/src/tools.rs:55` requires the field, and `phone/project/run.rs:105–116` offers Stop whenever state differs from idle, including loading and errors. Model unavailable explicitly. Show the selected target from `starts` and `how`, enable actions only for known states, and preserve action errors separately from refresh errors.

**Bound data before copying it.** `remote-client/src/session.rs:109,119,186` uses unbounded queues alongside a 512 MiB frame ceiling in `remote-protocol/src/codec.rs`. `agent-chat/core/src/item_pages.rs:133` clones complete tool calls into outlines, including potentially large artifact HTML and subagent output. Send summaries with IDs and fetch details on demand. Limit queue bytes and ensure one slow chat cannot block others. On Android, `GpuiInputActivity.java:321–362` reads the entire image into memory and copies it before the chat checks the 20 MiB limit. Bound the stream during import and keep the original input session with the result. Otherwise a delayed paste can land in the composer focused at completion.

**Give shared chat explicit host capabilities.** `phone/project.rs:157–168` silently ignores OpenAgent and OpenArtifact, while the shared work menu offers both. Android's `platform.rs:1166–1170` logs the whole URL instead of opening it. Suppress unsupported actions, avoid logging full links and implement open behavior in the host. The `/model` command in `crates/agent-chat/chat-ui/src/chat.rs:493–500` only toggles the desktop popover flag. Route it and the mobile button through one picker-opening method.

**Separate release work from architecture.** The app currently uses a private file for the SSH key (`mobile/android/src/lib.rs:44–46`). Before broader distribution, decide whether to use a protected wrapping key or a non-exportable signing interface. The current Secrets API requires reading an OpenSSH private key into memory. Also reconcile `docs/mobile.md` with actual device testing and add an Android build and device smoke test to CI. Desktop workspace jobs skip the Android-specific code.

## Evidence and limits

The selected Linux tests passed in the original working directory with both ignored entry points present. I counted 186 tests across mobile, chat, remote, and the two server integration tests, plus five opt-in OpenSSH tests. I checked the Android Cargo graph and inspected the existing debug APK. I did not rebuild the APK, run a physical device, build iOS or audit every vendored line.

The [regression test patch](regression-tests.patch) is unapplied and targets `beab77c`. It adds eight reproductions and test-only counters. Each test failed on the reviewed implementation in a separate source copy. These are diagnostic tests with short waits. Replace timing checks with explicit synchronization where possible before adopting them in CI.

| Test | Observation |
| --- | --- |
| review_password_prompt_retains_host | A new profile had no pin at the password prompt. |
| review_revert_is_bound_to_current_connection | A queued Revert overwrote newer contents in the scripted machine's disposable directory after reconnect. |
| review_writer_failure | Closing only the outbound side left a request pending. |
| review_invalid_reply | A malformed response with the right ID left the request pending. |
| review_chat_already_ended | A ChatEnded sent immediately after the open response left the stream waiting for EOF. |
| review_ime_newline | Committing a newline through the GPUI text-input path produced no search results. This simulates the bridge's text operation. |
| review_forget_disconnects | One watch remained connected after removal. |
| review_back_stops_poll | A second get_status request arrived after leaving Run. |

## Verification for the implementer

Run from the repository root. Start in a disposable copy of the reviewed tree with both entry points present. If checking out the exact baseline, copy this entire folder to `docs/mobile-review/` in that checkout first. Use a separate Cargo target directory for each checkout.

```sh
git apply --check docs/mobile-review/regression-tests.patch
git apply docs/mobile-review/regression-tests.patch
cargo test --locked --lib --no-fail-fast -p code-code-mobile -p code-code-remote-client -- '::review_'
```

Expect eight failures on the baseline. Port the relevant assertions with each fix. Preserve the behavior under test if the implementation changes. For example, a transient fingerprint bound to the authentication challenge may replace the profile field inspected by the diagnostic test. If offline Revert becomes disabled, verify it cannot dispatch. If the IME emits a Search action, test that path directly. Add separate coverage for hidden files, changed host keys, failed pin persistence and duplicate profile names.

After the fixes, verify the tracked tree in a fresh checkout. Run the server integration tests with isolated state. Then build Android using the repository's Docker script and inspect the packaged native libraries.

```sh
cargo test --locked -p code-code-mobile --no-run
cargo test --locked --no-fail-fast -p code-code-mobile -p code-code-remote-client -p code-code-remote-protocol -p agent-chat-ui -p agent-chat-host -p agent-chat-core -p code-code-remote -p code-code --lib --tests
bash mobile/android/build.sh
unzip -Z1 mobile/android/dist/code-code.apk | grep '^lib/'
```

Record which targets and devices were actually tested. On Android, exercise first sign-in, Search, multiline chat, attachment import, Back, rotation, backgrounding and Activity recreation with an active draft. Verify that a pending approval is answered exactly once across reconnection. Update [the mobile plan](../mobile.md) with the results.
