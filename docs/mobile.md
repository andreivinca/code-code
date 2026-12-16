# code-code on phones

Implementation proposal, 16 December 2026. Target Android and iPhone. The first release
assumes that the user can already reach a computer over SSH. The proposed priority is
to continue work with agents away from the desk, then review and run their changes.

## Required architecture

Reuse GPUI Kit and the existing [agent-chat-ui](../crates/agent-chat/chat-ui/src)
on Android and iPhone ([D-33](decisions.md#d-33-gpui-on-phones)). Build a phone
layout in Rust. Keep one implementation of the conversation, including its
state, streaming, item rendering, composer, approvals and questions. The native
hosts supply the OS window, rendering surface, lifecycle, keyboard integration,
accessibility and secure storage. GPUI owns the screens and navigation.

The first device test runs the shared chat against a scripted conversation.
The first connected test starts a conversation on desktop, continues the same
thread on a phone, locks it while the agent works, then answers a pending
approval exactly once. No repository, project engine, shell, local agent, plugin,
MCP listener or local project picker belongs on the phone.

### Getting the shared chat running

1. Mount the existing [ChatView](../crates/agent-chat/chat-ui/src/chat.rs) with
   an [AppStore](../crates/agent-chat/chat-ui/src/store.rs) in a narrow GPUI
   window. **Done** in [mobile/rust](../mobile/rust/src): the
   [scripted host](../mobile/rust/src/scripted.rs) runs `agent-chat-host`
   inside the app (`Host::open`, `Host::serve`) with a
   [scripted agent](../mobile/rust/src/scripted/agent.rs) as its only agent,
   and the chat reaches it through a [Link](../crates/agent-chat/connect/src/connection.rs)
   over an in-memory stream. The handshake, snapshots, deltas and requests are
   the host's own. The agent thinks, reads, searches, edits, runs tests with
   streamed output, answers in Markdown and waits for a commit approval. Tests
   cover the conversation over the Link and the phone clicking the approval.
   `cargo run -p code-code-mobile --features preview --bin code-code-mobile-preview`
   shows it in a 390×844 window. The fixture needs no agent or SSH, and only
   the tests and the `preview` feature build it: the app goes without it.
2. Add a phone layout to the shared view. **Done**: the global
   [Layout](../crates/agent-chat/chat-ui/src/layout.rs) (`Desktop`, `Phone`)
   gives the [palette](../crates/agent-chat/chat-ui/src/theme.rs) a narrower
   gutter, finger-sized round buttons and taller header rows; on a phone the
   key hints are hidden, the copy buttons always show, the composer is full
   size and the model picker opens in a bottom sheet. `ChatView::set_header_start`
   puts the phone's Back in the chat's header. The phone's tests answer the same
   approval in both layouts.
3. Isolate desktop services in [host.rs](../crates/agent-chat/chat-ui/src/host.rs)
   and the connector. **Checked**: `code-code-mobile` type-checks for
   `aarch64-linux-android` and `aarch64-apple-ios` as it is (shared chat,
   GPUI Kit with its tree-sitter grammars, russh with ring). The kinds'
   icons come from the core's catalog (`plugin::icons`), not their plugins.
   The phone never builds `Where::Here` or `Where::Ssh`, so the process
   launchers stay compiled in. A remote thread's images already come through
   its host (`ReadPath`). The phone opens the files a chat names, and a
   turn's changes, through the machine's `read_file` and Changes tab, and the
   links it names in the system browser, on the user's tap.
4. Mount the same view in a mobile GPUI root. **iOS written, not built**:
   [the app's entry](../mobile/rust/src/bin/app.rs) runs on
   `gpui_platform::application()` (`gpui-pre-ios` 0.3.16, our GPUI version)
   with the device key in the Keychain (this device only: never synced, never restored onto another phone);
   [mobile/ios](../mobile/ios) holds its `Info.plist` and a `build.sh` for the
   simulator or a device. It needs a Mac with Xcode: GPUI's Metal shaders are
   built by `xcrun`, so no other system checks the entry. The phone's root
   keeps clear of the safe area and the keyboard (`Window::insets`) and tries
   the machines again when the window becomes active. **Android: built, on a
   phone untested**: [mobile/android](../mobile/android) runs the same app on
   [gpui-mobile](../mobile/android/gpui-mobile/VENDORED.md), GPUI's Android
   platform vendored and brought from 0.3.12 to our 0.3.16, as a NativeActivity
   with GPUI drawn by wgpu. `mobile/android/build.sh` builds the arm64 APK in
   Docker (SDK, NDK, Gradle and cargo-ndk stay in the image) into
   `mobile/android/dist`. The device key is a 0600 file in the app's private
   storage until the Keystore is behind [Secrets](../mobile/rust/src/secrets.rs);
   gpui-mobile opens links with an `ACTION_VIEW` Intent. A phone has
   none of the fonts GPUI falls back to by name, so the app carries
   [its own](../mobile/rust/src/fonts.rs): IBM Plex Sans as that fallback,
   JetBrains Mono for code. The process ends with the app, since
   gpui-mobile's platform can start once per process.

### Implementation status

Everything below lives in [mobile/rust](../mobile/rust/src) (not a default
member: `cargo test -p code-code-mobile`), [crates/remote-protocol](../crates/remote-protocol/src)
and [crates/remote-client](../crates/remote-client/src); the Android host in
[mobile/android](../mobile/android). No device has run it yet.

| Part | State | Tested by |
| --- | --- | --- |
| Wire protocol | `code-code-remote-protocol`: the one definition of the messages, for the desktop's plugin and the phone alike (D-34), with the engine's types and the workspace data they carry; async framing bounded before allocating (4 KiB header, 512 MiB message) | Split and oversized frames; the async frames read as the blocking ones |
| Session | `code-code-remote-client`: handshake with a protocol check (`Incompatible` names who updates), requests by id, live project list, chats as length-prefixed streams, `ChatEnded` per chat | A fake server; a real `code-code serve` through `--remote-stdio` ([tests/phone_client.rs](../tests/phone_client.rs)) |
| SSH | as the desktop reaches a machine: the running code-code at the port of its `remote.json` (a forwarded channel, as `ssh -W`), else russh exec of `code-code --remote-stdio` without a PTY; host key trusted first and pinned by fingerprint, Ed25519 device key added with the account's password once, stderr kept apart, exit 127 explained | A private OpenSSH `sshd` (`cargo test -p code-code-remote-client -- --ignored`) |
| Mobile Link | [machine.rs](../mobile/rust/src/machine.rs): chats open through whichever connection is up, waiting for one | The phone's chat tests over the scripted machine |
| Profiles and secrets | [profiles.rs](../mobile/rust/src/profiles.rs): metadata and the last place as JSON, written whole; the key in [secrets.rs](../mobile/rust/src/secrets.rs) (Keychain on iOS, a 0600 file elsewhere) | Unit tests |
| Screens | [phone](../mobile/rust/src/phone.rs): Projects (the machines' bands and their projects, as the desktop's panel, each project with the dots of its chat's threads: the active ones the phone keeps for that chat, then those at work that the machine's host tells; a dot opens its thread), Add machine (grouped fields), a machine not online yet (its connection state, the password once, Trust for a changed host key, Forget; it leaves for Projects once the machine is online), folders (from a band's +), a project's list of pages (Chat, Explorer, Search, Changes, Run; a thread's dot opens the chat above it), each page above the list with a bottom bar of the others and a round chat button, the chat without the bar, a file with line numbers | [Tapped through](../mobile/rust/src/phone/tests.rs) on a [scripted machine](../mobile/rust/src/scripted/machine.rs): a code-code inside the app that speaks the protocol with the scripted host behind `OpenChat` |
| Recovery | Reconnect after 1 s doubling to 30 s, watches restored on each connection, the chat's store reconnecting through the Link; a send that fails goes back to the composer, never replayed; `Phone::resume` on foreground | A machine that hangs up |
| Review and run | Typed, bounded tools: `list_files` (one level at a time), `search_files` (200 matches), `get_git_changes` (names only), `revert_git_changes`, `read_file` (2000 lines), `get_status`, `start` (not waiting for the build), `stop`, `get_terminal_output` (200 lines, every 2 s while shown) | The scripted machine's tools |

`cargo run -p code-code-mobile --features preview --bin code-code-mobile-preview` shows it all
in a 390×844 window on the scripted machine, which asks for its password
the first time. `cargo run -p code-code-mobile --bin code-code-mobile -- <folder>`
runs the app on a desktop against real machines over SSH.

Left: running it on an Android phone, the Keystore there (above), building and running on an iPhone, the device checks
of step 1 and of the review below, the desktop → phone → desktop scenario on real machines, a diff
view in Changes (the per-file diff request is still to add on the desktop),
toasts for the chat's notices, and Back on iOS (Android's Back arrives as
Escape, bound to `GoBack`: an open dialog or sheet closes, else the page goes back within
itself as its header's Back does (the Explorer goes up a folder), else the screen below, and on Projects a second Back
within two seconds, announced by a toast, closes the app).

### Review of 16 December 2026

The review (in `docs/mobile-review` while it is worked through) is implemented in its order:

1. The entry points are tracked (`.gitignore` hid `mobile/rust/src/bin/`), and
   [tests/phone_client.rs](../tests/phone_client.rs) keeps the server's and the
   relay's state in its temporary home, on Linux and macOS alike (it is a
   Unix-only test).
2. A password goes only to the host key the machine showed first: the phone
   pins the key it sees before asking for the password, and says so when it
   can't keep it. A changed key names the machine's address. Revert takes its
   files from what the filter shows, says how many and which, goes only
   through the connection the changes were read through, and reads them again
   when it fails.
3. A session ends one way, whichever side fails: a lost writer or an
   unreadable message ends it, failing what waits; an unreadable answer fails
   only its request. Requests have deadlines (30 s, 120 s for the slow tools),
   at most 32 are in flight, and a chat's route is in place before its opener
   hears of it. What a request leaves behind is in the follow-up below.
4. The keyboard follows the focused field ([keyboard.rs](../mobile/rust/src/keyboard.rs)):
   lines, a line, a search (and a Search button), a password.
5. Chats and their images are routed by the profile's id, not its name;
   Forget ends the machine's session and its chat client. Run polls one read
   at a time while it is the screen on top and the app is active, offers
   nothing for a folder, says what starts and how, and keeps its action's
   error apart from the refresh's. Every read is a task its screen owns.
6. A paste is read up to 20 MiB and lands only in the field it was pasted in;
   the phone hides Open on agents and artifacts, which it can't show; `/model`
   and the model chip open the same picker; links open in the browser.
7. The phone's grouped rows and the model sheet's are
   [touch-kit](../crates/touch-kit/src/lib.rs)'s; the desktop's Changes panel
   and the phone's build their tree with `git::change_tree`. The scripted
   machine and the preview need the `preview` feature, the phone takes the
   kinds' icons from `plugin::icons` instead of four plugins, gpui-mobile's
   widgets are behind its `components` feature, and the APK carries one
   native library, which `build.sh` checks.

A second look the same day reproduced seven failures of that work; each is
fixed, and the tests named keep it so:

1. Git takes a revert's paths literally (`git --literal-pathspecs`): `[ab].txt`
   or `*.rs` reverts that one file, a name starting with `-` is a path, and a
   new file's revert leaves the others' staged entries. Core's
   `git::revert::tests`: `a_path_with_brackets_reverts_that_file_alone`,
   `a_new_file_with_brackets_leaves_the_index_of_the_others`,
   `names_that_look_like_options_or_plain_ones_revert`.
2. A rename reverts only while its original path is free, in the index and on
   disk (a dangling link holds it); otherwise the whole revert is refused before
   anything is written, and the confirmation names both paths.
   `a_rename_whose_original_holds_new_work_is_refused_untouched`,
   `a_rename_reverts_to_its_original`,
   `a_dangling_link_in_a_rename_s_original_place_counts_as_taken`, and the
   phone's `the_confirmation_of_a_rename_names_both_its_paths`.
3. A revert goes by version: `get_git_changes` with `include_revert_versions`
   gives each change one (a hash of HEAD, the change, its index entries and
   what is on disk), and `revert_git_changes` with `reviewed_changes` checks
   them all, under one lock, before writing anything. A change that moved on
   since it was shown (an edit of the same size, a staged change, a new commit,
   a rewritten untracked file) refuses the revert; an unrelated edit doesn't.
   The phone reverts only by version: a change without one, or a code-code too
   old to give them, says why instead. Without commits a new file is removed; a
   HEAD that doesn't read deletes nothing. Core's
   `a_change_reverted_by_its_version_is_refused_once_it_moved_on`,
   `a_change_named_twice_is_refused`, `without_commits_a_new_file_is_removed`,
   `a_head_that_does_not_read_deletes_nothing`; against `code-code serve`,
   `tests/phone_client.rs`'s `a_revert_takes_only_the_changes_as_the_phone_was_given_them`;
   the phone's `a_revert_of_a_file_edited_since_it_was_shown_is_refused` and
   `a_change_without_a_version_is_not_reverted_from_the_phone`.
4. A request's deadline counts from when it is asked, and a request given up
   or out of time before it is written is never written. Once written, it goes
   out whole; unanswered, it fails as `OutcomeUnknown`, since the machine may
   have done it. `a_request_out_of_time_before_it_was_written_is_never_written`,
   `a_request_given_up_before_it_was_written_is_never_written`,
   `a_request_written_and_never_answered_has_an_unknown_outcome`,
   `a_request_given_up_while_it_is_written_is_written_whole`.
5. A writer the connection no longer takes from ends the session after 3
   minutes of one write, and closing stops it at once, without a last flush.
   `closing_while_a_write_waits_stops_everything_at_once`, with
   `a_connection_that_takes_nothing_more_ends_the_session`.
6. A chat the machine opened that no one takes (its opener left, or its answer
   was never read) is closed there, ahead of the queued messages; more such
   closings than the control queue holds (64) end the session.
   `a_chat_opened_after_its_opener_left_is_closed_there`,
   `a_chat_answered_and_never_taken_is_closed_there`,
   `the_closing_of_a_chat_no_one_took_goes_ahead_of_a_full_queue`,
   `too_many_chats_to_close_end_the_session`.
7. "Open on" opens one project at a time: the screen shows "Opening…" before it
   asks, so a second tap, Up or a row, even one landing before the screen is
   drawn again, does nothing; Back stays available, and a late answer after it
   changes nothing. A failure lists the folder again under why; a folder listed
   before a reconnection is listed again through the new connection; an
   unanswered opening shows the project if the machine, once connected, lists
   it. The phone's `a_double_tap_opens_a_folder_once`,
   `a_double_tap_opens_a_project_file_once`,
   `what_is_tapped_while_a_folder_opens_does_nothing`,
   `back_while_a_folder_opens_stays_back`,
   `after_a_failed_opening_the_folder_opens_when_asked_again`,
   `a_folder_listed_before_a_reconnection_opens_through_the_new_one`,
   `an_opening_that_went_unanswered_shows_the_project_the_machine_lists`.

Running these alongside the whole suite found three more races, fixed too. A
connection whose host key couldn't be kept could still come up: dropping its
work stopped it only at its next wait, and what follows a connection now
changes the machine only while no connection ended since its dial. The phone
also went by a profile change whose write had failed; it keeps one only once
written now. And a read could go through a session that had just ended, before
the machine heard of it; the machine hands out only a session that goes on.
`a_host_key_that_cannot_be_kept_stops_the_connection` and the profiles'
`a_change_that_cannot_be_written_is_not_kept` keep the first two;
`an_opening_that_went_unanswered_shows_the_project_the_machine_lists` the third.

### Audit and architecture review of `63e4094`

The third look (in `docs/mobile-review` while it is worked through:
`audit.md` for what still failed, `architecture.md` for the structure)
reproduced ten failures; each is fixed, and the test named keeps it so.

- A revert takes each change's paths as git lists them, bytes and all: `git
  status -z` is read as bytes, and a name that isn't text can't be reverted,
  so it can't stand for another file. Exactly one record must match a path
  (`a_path_git_lists_twice_is_refused`; the desktop's `revert_paths` too), and
  on Unix a backslash stays part of a name.
  `a_name_that_is_not_text_deletes_nothing_else`.
- Nothing a revert writes may replace a folder or go through a file: a folder
  where a tracked file was, a staged file inside a reverted path, a file in
  the place of a reverted file's folder, all refuse the whole revert before
  anything is written. `a_folder_in_a_file_s_place_and_its_ignored_files_survive`,
  `a_staged_file_inside_a_reverted_path_survives`,
  `a_file_in_a_folder_s_place_survives`,
  `a_staged_file_at_a_rename_s_original_is_kept`.
- A rename reverts in one `git restore` of both its names, so an edited
  rename reverts whole (`an_edited_rename_reverts_whole`); without commits, a
  file edited since it was staged is refused rather than unstaged
  (`without_commits_a_file_edited_since_it_was_staged_is_refused`).
- Each change is checked against its version again right before it is
  written, under a lock per worktree: an edit made while a revert runs stops
  it there (`an_edit_made_while_the_revert_runs_survives`). The phone doesn't
  read the changes again while its revert runs
  (`changes_shown_again_while_a_revert_runs_are_what_it_left`).
- A message or request is written and flushed within one deadline, the
  request's own: a machine that takes it too slowly ends the session
  (`a_request_taken_too_slowly_ends_the_session_by_its_deadline`). `Ended` is
  the session's last event (`ended_is_the_last_event_even_with_a_project_list_ready`).
- An opening whose answer was lost shows the project only when the machine
  lists exactly one at the path asked for: a folder is never taken for the
  solution in it. `an_unanswered_folder_opening_shows_the_folder_listed_after_its_solution`,
  `…_before_its_solution`, `an_unanswered_folder_opening_never_shows_its_solution_for_it`.
- The documentation builds with warnings as errors.

A multi-file revert is not a transaction. Every change is checked before
any is written, and each again just before its own write; a change that moved
on in between stops the revert there, and the error names the changes reverted
before it, which stay reverted. A save landing after a change's last check
and during its write can still be lost.

From the architecture review:

- A project's pages are made when they first show, the chat with its store:
  the list of pages opens no chat (`a_project_s_list_of_pages_opens_no_chat_until_its_chat_shows`),
  showing the chat again reuses it, and it closes with the list
  (`a_project_s_chat_lives_as_long_as_its_list_of_pages`). A chat's connection
  serves its machine's thread images only while the chat lives
  (`agent_chat_ui::host::Offered`).
- Back has one route: an open dialog or sheet first, then the page (the
  Explorer goes up as its header does), then the screen below.
  `the_system_s_back_goes_up_the_explorer_as_its_header_s_does`,
  `back_closes_a_dialog_and_stays_on_its_page`,
  `back_from_a_focused_field_leaves_only_its_page`,
  `back_while_a_folder_lists_leaves_it_unlisted`; the phone has no dialog over
  a sheet.
- Touch-kit holds the rem-size wrapper the phone and the desktop share and the
  pressable row of the phone's lists and the model sheet; the switch's buttons
  take a finger's 44 px. The phone's screens draw with their own palette from
  the theme, not the chat's settings, and the fleet gets its runtime from the
  app. The kinds' icons and colors come from `plugin::icons` on both sides, a
  kind it doesn't know drawn as a folder in the accent.
- `gpui-kit` is declared once in the workspace; the Android image is rebuilt
  from Docker's cache on each build, with Rust and cargo-ndk pinned, and both
  phone builds pass `--locked`.
- The app installs into a running GPUI app (`app::install`), shared with the
  preview. What the keyboard pastes is limited by the app (the chat's
  attachment limit, given to `on_keyboard_content`), and at most that much
  waits on the way.
- Paths of another machine are compared, shown relative and joined by core's
  `paths::spelled_below` and `spelled_join` (`/api` no longer holds `/api2`).
  The machines and chats are written whole by one helper and kept only once
  written; Forget removes the machine first and keeps it, connected, when that
  can't be written, and chats left over are forgotten at the next start
  (`a_machine_that_cannot_be_forgotten_stays_connected`,
  `the_chats_of_machines_no_longer_known_are_forgotten`).

Left for later, as the review asks: trimming the chat's tree-sitter grammars
(measure a release build first), splitting the engine out of core in stages,
and replacing the Android lifecycle workaround (needs device tests).

Tested on Linux only: `cargo clippy --workspace --all-targets` (and the phone
with `--features preview`) without warnings; the review's `cargo test` list
with core, gui and the plugins; the OpenSSH tests (`--ignored`); the APK built
with `mobile/android/build.sh`, holding only `lib/arm64-v8a/libcode_code_android.so`
(92 MB). No phone ran it, nor Windows, macOS or iOS, and the preview's window
wasn't opened (no display). The follow-up's fixes were tested the same way,
on Linux, with the review's `cargo test` list, `tests/phone_client.rs`, the
whole workspace's tests and clippy; no phone ran them. The third look's
were tested so too, with the documentation built with warnings as errors, the
review's dependency check and the APK built again; no phone ran them either.

Before distribution, still:

- The device checks the review lists: first sign-in, Search, multiline chat,
  attachment import, Back, rotation, backgrounding and Activity recreation
  with a draft, one answer to an approval across a reconnection.
- The Android lifecycle: the Activity still ends the process
  (`std::process::exit(0)` in `mobile/android/src/lib.rs`), even on failure.
  The checks above come before the lifecycle prototype replaces it.
- An Android build and smoke test in CI.
- The memory limits: a chat's route drops a single frame above 64 MiB, even
  without a backlog, while the host's protocol allows 256 MiB; the outgoing
  limit counts messages, not bytes; `item_pages`' outline still clones whole
  work items. Page large content, budget queued bytes, say when something is
  too large, and test a large snapshot with a second chat active.
- The decision on the Keystore.

### GPUI compatibility

The [GPUI Kit mobile guide](https://gpui-kit.com/docs/mobile/) reports limited chat
testing on both platforms. It documents the Swift container in detail, with less
coverage for Android. The pinned example uses `gpui-pre 0.3.4`, whereas
[our lockfile](../Cargo.lock) has Kit 0.13.0 and `gpui-pre 0.3.16`. Mobile also
excludes the desktop application entry point. A successful build of the example
alone would tell us little about reusing our views.

For the trial, use an isolated Cargo manifest and lockfile. Reproduce the upstream
example first, then align Kit, platform and renderer on a single GPUI version.
Check the resolved packages with `cargo tree -d` for each mobile target. Test Kit
with default features disabled and the required backend, component and asset
features selected explicitly. Keep desktop versions fixed during the prototype.
If the platform adapter needs a patch, isolate and pin it, record the upstream
issue and test the patch on both platforms before adding features.

## What already works

| Existing code | Implication |
| --- | --- |
| [SSH connector](../crates/plugins/remote/src/connect.rs) and [relay](../crates/plugins/remote/src/relay.rs) | Desktop launches system SSH, probes the shell and can forward directly. On a phone use an embedded SSH library to run the fixed command `code-code --remote-stdio` without a PTY. The relay finds the existing engine or starts `code-code serve` and handles the loopback token on the computer. |
| [Protocol](../crates/plugins/remote/src/protocol.rs) and [session](../crates/plugins/remote/src/server/session.rs) | The client can watch projects and open chat independently of `Attach`. The list includes only projects local to that computer. Connecting through another machine is a separate feature. |
| [Replica](../crates/plugins/remote/src/replica.rs) and [engine](../crates/core/Cargo.toml) | A desktop replica brings document, tree, terminal and debug state. Avoid its memory and network cost for chat and project lists. |
| [Chat adapter](../crates/chat/src/link.rs), [connection](../crates/agent-chat/connect/src/connection.rs) and [store](../crates/agent-chat/chat-ui/src/store.rs) | Reuse the framed stream conversion and `loft_client::Client::connect_over`. The current opener needs an `Ide`, the connector can spawn processes and the store owns GPUI entities. Keep the store and supply a mobile Link. |
| [Desktop theme](../crates/gui/src/theme.rs) and [chat view](../crates/gui/src/shell/agent_chat.rs) | Share semantic colors, icons, message styles and terminology. Desktop panels, key bindings, hover menus and window state stay in the desktop app. |

**Local probe.** With the existing Linux debug binary, a temporary home and a
temporary folder project, I ran `code-code serve <folder>` and connected a second
process through `--remote-stdio`. A framed `Hello` returned protocol 10 and
`WatchProjects` returned the folder with its name, path, directory, kind and
detail without attaching. This exercised the relay to a running server. SSH,
cold start, live updates, chat and mobile builds still need device or integration tests.

## Phone experience

Keep the same hierarchy and vocabulary. Put the current machine and project in the
header so the user always knows where a message or action goes.

```text
Projects          +       Add remote machine      api · Work PC
                          ‹                       ‹ Threads       ⋯
▭ ● Work PC   ⚇ + ⌄       ┌ Name   Work PC  ┐     Fix login
  ▣ api       main        │ Host   workpc   │     Agent response
  ▣ web       feature/a   └ Port   22       ┘     Code / tool details
▭ Buildbox  Offline       ┌ User   andrei   ┘     Review request
                          [   Add machine   ]     [Message…]   Send
                                                  Chat  Changes  Run
```

- The first screen is the desktop's Projects panel: each machine as a band (a
  green dot while online, otherwise what keeps it from being; its Lead and
  Open buttons), its projects under it with their tiles; the header's + adds
  a machine on a form of grouped fields. Connect to every machine, restore
  the last location. Removing a profile only forgets the connection. Going
  back never closes a project on the computer.
- A machine's band, while it isn't online, opens its screen: the password it
  asks for, a changed host key, why it isn't reachable, Forget. Online, it
  opens to Lead and its live project list. Lead uses `Welcome.home`
  and remains useful with zero projects. If home is missing, explain why Lead is
  unavailable. Project chat uses the remote `dir`, which may differ from the
  project file `path`. Treat both as opaque strings, including Windows paths.
- A project opens to the list of its pages: Chat, Explorer, Search, Changes,
  Run. A page other than the chat has a bar at the bottom, a pill of the
  others with the chat's round button at its end; the chat has no bar, and
  its Back returns to the list. In Explorer the header's back goes up a
  folder, and leaves the page from the project's top. Changes is the desktop's panel: a tree of
  the folders (or a list, the desktop's switch and icons), the letter of
  each change in its color, a long press reverting a file or a folder's
  files after the desktop's question, and a filter of their paths. The chat opens on its recent thread or
  thread list. Use full screens for
  conversations, bottom sheets for thread and model selection, and the GPUI
  multiline composer above the keyboard. Keep scroll position when reading
  history and offer a jump to new messages. Collapse long tool output.
- Show the machine, project, operation and details before an approval. A decision
  already taken on desktop must disappear after synchronization. Never silently
  approve unsupported prompts.
- Add Changes and Run tabs only when implemented. Use a single-column diff, a
  file viewer with line numbers, and a bounded log with a visible Stop action.
  Use Sabra2's dark palette ([colors.rs](../mobile/rust/src/phone/colors.rs):
  page `#06070b`, surfaces `#292b31`, primary `#8ca1b7`), its measures
  ([ui.rs](../mobile/rust/src/phone/ui.rs): the 4/8/12/16/24 spacing, round
  44 header buttons, grouped rows, the floating bottom bar) and the existing
  Git colors. Pair status colors with labels, support text scaling and screen readers,
  and replace hover actions with visible buttons.
- “Open on Work PC” browses only that computer using `ListDirectory` and
  `OpenProject`. Explain that opening changes the computer's project list.
  No local folder picker, even when offline.

## Client boundary

```text
iOS host                       Android host
        └─────── GPUI mobile root ─────┘
                  Phone navigation
                  Shared agent-chat-ui
                           │
                  Rust session per machine
                 ├── projects and connection state
                 ├── chat models and subscriptions
                 └── remote protocol over SSH exec
                           │
                 code-code --remote-stdio
                           │
                 desktop or headless engine
                     └── agent-chat-host
```

1. **Wire protocol.** Move the plugin's messages, with the workspace data they
   carry, to `crates/remote-protocol`, used by the plugin and the phone alike
   (D-34). Bound header and payload sizes before allocating, handle split
   frames and separate SSH stderr from framed stdout. Correlate responses by
   request ID.
2. **Session.** Put SSH and protocol state in `crates/remote-client`. Use a
   Tokio runtime off the UI thread, bounded queues and cancellation on machine
   switch. Send `Hello`, check `Welcome.protocol` against the supported set
   (initially 10), then `WatchProjects`. Replace the list on each `Projects`
   event. On mismatch show both versions and the required update. Desktop
   protocol revisions also cover unrelated workspace changes. Before public
   release, test the store build against supported desktop versions and plan a
   stable capability handshake if lockstep releases become impractical.
3. **Chat.** On demand send `OpenChat`. Route `Chat` and `ChatFrame` by chat
   ID, adapting their JSON strings to the length-prefixed stream expected by
   Loft. Handle `ChatEnded` independently from SSH loss. Replace the scripted
   link with a mobile `Link` that opens this stream on demand. Let the existing
   store manage subscriptions, snapshots, deltas and thread selection. Keep the
   pinned Loft revision and check its dependency tree on both targets.
4. **Phone UI.** Put the GPUI root and navigation in `mobile/rust` and the
   platform adapters in `mobile/ios` and `mobile/android`. Keep all chat
   messages, models and commands inside Rust. Map OS back gestures and
   foreground events to GPUI actions. Keep platform calls narrow, for example
   signing with the device key or reporting keyboard bounds.
5. **Recovery.** Assume suspension can break the socket. On foreground or
   network change, reconnect with bounded backoff, repeat the handshake,
   restore watches and fetch authoritative thread state. Discard old session
   events. Preserve the draft in memory. Mark sends with uncertain delivery
   for reconciliation and never replay messages, approvals or run commands
   automatically. Work continues on the computer. Defer background notifications.

### Connection and trust

- Prototype [russh](https://docs.rs/russh/latest/russh/struct.Channel.html)
  against Windows OpenSSH and Linux. Require a reachable SSH endpoint over
  LAN or an existing VPN and `code-code` on the remote SSH session's PATH for
  the first release. This is stricter than desktop. Show actionable errors for
  missing binaries and unavailable agent hosts. No new public service or exposed MCP port.
- Use [server key verification](https://docs.rs/russh/latest/russh/client/trait.Handler.html)
  as `ssh` does: trust a new machine's host key on the first connection, pin it,
  and block a changed one until the user trusts it again, knowing why.
- The phone signs in with a dedicated device SSH key, never shown. A machine
  that doesn't list it yet asks for the account's password once, as `ssh`
  does; signed in with it, the phone adds its key to `~/.ssh/authorized_keys`
  there, as `ssh-copy-id` does (a POSIX `sh`; a Windows machine keeps asking),
  and doesn't keep the password. Revoking is removing its `code-code phone`
  line there. Test native signing interoperability early.
  Use [Apple Keychain](https://developer.apple.com/documentation/security/storing-keys-in-the-keychain)
  and [Android Keystore](https://developer.android.com/reference/android/security/keystore/KeyProtection)
  for key protection. Keep secrets out of profile JSON, logs and backups.
  Save only profile metadata and last navigation IDs by default.
- An SSH account can have broad access. Hiding buttons is no authorization
  boundary. Treat enrollment as granting access to that account. Require
  explicit user gestures for clipboard and external links. Keep artifacts
  addressed to desktop loopback out of scope until they have a remote transport.

## Delivery order and acceptance

| Step | Work | Evidence required to move on |
| --- | --- | --- |
| 1. Shared chat on phones | Run the scripted conversation in both GPUI layouts, then on Android and iPhone. | The same ChatView renders and responds to the fixture on both phones. Desktop tests pass. Record reproducible builds, frame timings and peak memory. |
| 2. Portable remote client | Test framing against the desktop plugin and an isolated headless server. Connect through embedded SSH and swap in the live Link. | Both devices watch projects without Attach and open a live chat. Verify signing, malformed frames, incompatible versions and disconnects. |
| 3. First working conversation | Add profiles, project list, Lead, project threads, new thread, streaming, stop and approvals. | Complete the desktop → phone → desktop scenario with the same thread. Verify a machine with no projects, Windows paths, a closed project and two devices answering one prompt. |
| 4. Private beta | Add remote folder browsing, recovery, secure storage, accessibility checks and signed test builds. | Test Wi-Fi to cellular over a reachable network, lock/unlock, process restart, rotated host key, absent agent host and lost acknowledgement. No duplicate actions or local projects. |
| 5. Review and run | Add Changes, Files and Run incrementally using typed adapters over existing remote `Request::Tool` calls. | Verify results against desktop, cap output and measure transfer on a large project before expanding scope. |

**Device checks for step 1.** Run the same long conversation with Markdown,
code, tool calls, questions, approvals, selection and streaming updates on both
devices. Test keyboard composition, back gestures, rotation, VoiceOver/TalkBack,
background/resume and repeated screen entry. Require usable reading order and
selection, no lost text or scroll jumps, no sustained memory growth and smooth
scrolling on a mid-range phone. Track failures as GPUI integration work.

For step 5, [existing tools](mcp.md) include `get_git_changes`, `read_file`,
`get_status`, `get_build_errors` and `get_terminal_output`. Use line ranges and
tail limits. The current Git diff option can return every changed file at once.
Start with metadata and add a bounded per-file request before enabling large diffs.
Check for effects on the desktop's active editor before using each tool. Add
build/run/stop only with a visible target and refreshed status. Leave interactive
terminals, editing, debugging, machine tunnels and push delivery for separate decisions.

**First pull request.** Add the scripted Link and a narrow GPUI preview that
exercises the shared ChatView. Verify streaming, a tool call and a pending
approval in both layouts. Follow with Android NDK and macOS/Xcode builds in
separate CI jobs. Keep mobile SDKs out of the default desktop build.
