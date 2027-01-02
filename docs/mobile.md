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

### Reusable phone controls

Use GPUI Kit and [Material 3](https://github.com/mizorewww/gpui-kit-material)
for standard controls. Projects uses icon buttons
and interactive tiles. Each thread dot keeps the chat's status colors and
uses a GPUI Base button with a Material ripple.

Chat and the floating Material toolbar use the same icon-only GPUI Base tabs.
The icons stay in place across pages, with Chat on the right. TalkBack reads
each tab's name. Material supplies the Changes badge and switches.
The phone theme supplies the Material color roles, and the asset source loads
Rounded symbols and the existing chat and project icons.

Use `icon_segments` for single-choice icon groups such as the Changes layout
and thread drawer grouping. It uses Material icon buttons with the chat
header's spacing and fixed corners. Selection changes only the colors.

On phones, use [the shared bottom sheet](../crates/touch-kit/src/controls/sheet.rs)
for contextual menus and pickers. The phone registers `init_sheets` before
opening windows. GPUI Base supplies the modal sheet and the phone supplies
the handle and header. Back, a tap on the backdrop or a downward drag dismiss
the panel. Every page supplies a `SheetHeader`
with its title, icon and optional subtitle, or `SheetHeader::named` for a name alone. The [shared style](../crates/touch-kit/src/controls/sheet_style.rs)
places the Material badge or Back button beside the title. It also owns
the spacing, headings, rounded groups and inset dividers. Let row labels
inherit the Material body-large size. Use `sheet_detail` for secondary text
so notes and values match the header subtitle and Material supporting text.

Use `open_menu` for flat commands, `open_grouped_menu` for sections with
icons and `ContextSheetExt` for long-press triggers. For multi-page pickers,
use `bottom_sheet` with `sheet_body`, `sheet_heading` and `sheet_list`
(Material list items) or `sheet_group` (custom rows). Supply the preferred
body height including bottom spacing. The sheet adds the header and limits
the total height to the available space. Drag the header down to dismiss a
sheet. Dragging its list down dismisses it only if the list was already at
the top when the gesture started. The phone mounts `sheet_scroll_guard`
before the screens so momentum from a dismissed sheet cannot scroll the
page underneath. In Work in, Back returns from branch or
worktree search to the choices before closing the sheet.

The [agent and model picker](../crates/agent-chat/chat-ui/src/model_picker/sheet.rs)
opens from the composer or `/model` (`/effort` and `/mode` open it at their page). It uses Material input chips with the
agents' logos and grouped lists for models, effort and permissions. You can
start a downward drag on a chip without selecting that agent.

The ring beside the model opens the thread's usage
([usage.rs](../crates/agent-chat/chat-ui/src/usage.rs)): the context window, the
plan's limits and the thread's tokens and cost, the same panel the desktop
shows in a popover. The host asks the agent for the limits without a session
(`Request::PlanLimits`) and keeps the answer for a minute.

Keep reusable composition in [touch-kit/src/controls](../crates/touch-kit/src/controls)
and export it from [controls.rs](../crates/touch-kit/src/controls.rs).
The shared tap targets use Material's ripple. Screens and chat sheets supply
their content and actions. Each screen owns its selection and navigation state.

Run `cargo test -p code-code-touch-kit` for the controls. Try them in context
with `cargo run -p code-code-mobile --features preview --bin code-code-mobile-preview`.
The project toolbar switches between Explorer, Changes, Run and Chat. In a thread
it shares the conversation's background and shows just the icons below the
composer. On the list of threads it floats, as on the other pages. It hides while the
keyboard is open and returns when the
keyboard closes, even if the composer retains focus. The Changes badge
counts modified files. Artifacts in the header lists published items, the
images of the agent's replies, what it left running in the background (with a button that stops
each), its subagents and the threads it started, closed ones too, with
their combined count on its badge. Tap a thread to open it, in its own project's chat when it is of another. Explorer's search bar
finds text across the thread's workspace. Select a match to open its file.
From the list of threads the pages act on the project's own folder, on the branch it
is on, and Chat starts a new thread.

A SQL server has Data, Query and Chat instead. Data shows its databases a
level at a time; tap a table to see its columns, its button to read its rows,
and long-press an item for its other actions. Query is the editor area of the
computer: the documents of the thread's session, under the titles they have
there, so a query its agent opened or ran is there too. At its top are the
database the query runs in, **+** for a new query, **Run**, and **…** with the
open documents and what closes the one shown. The results of a run show under
the query, drawn by the desktop's components
([view-ui](../crates/view-ui/src/lib.rs)): a tab for each and **Messages**,
the same **Export** buttons, an X that closes them. Drag the line above them to
share the page otherwise; the keyboard hides them while you type. **Edit Top
200 Rows** and **Design** open their grid as on the computer: double-tap a cell
to type in it, or long-press it for its menu (**Paste** fills a row with a copied
one), then **Apply**. Doing an action
again shows the document it opened.

Tap a picture in chat to open the gallery on its own screen. Use the header
buttons to zoom out, fit the picture or zoom in. When several pictures are
available, tap an arrow or a thumbnail to change pictures. The back arrow
and Android's Back both return to the conversation, or to the Artifacts
menu when the picture was opened from it.

On Android, pinch with two fingers to zoom in chat, in raster images opened
from the project and in SVG previews. Double-tap a chat image to zoom in
or fit it again. In the gallery or a raster file, tap **⋮** to copy, save,
share or open the image in another app. **Save Image As** opens Android's
document picker. The other actions use a temporary copy in the app cache.

### File previews

Markdown (`.md`, `.markdown`) and SVG open in preview. Tap **Show source**
in the header to read the file with line numbers, then **Show preview** to
switch back. Both views use the same copy, including unsaved edits on the
machine. Markdown file links open on that machine. Relative images in the
document's folder or its subfolders load inline.

PNG, JPEG, GIF, WebP, BMP, ICO and TIFF open in the full-screen image viewer.
Use **Zoom in** and **Zoom out** in the header and drag to pan. These
controls also work in the SVG preview. In Changes, tapping an added or
modified raster image opens its current picture. The phone reads text and
image bytes directly from the project or thread. Opening a file and going
Back leave the desktop tabs alone. The transfer limit for images and other
binary files is 16 MiB per file.

With protocol 2, a visible project or file can receive an agent's `open_file`
request or a debugger stop. The phone shows the source at the requested
line and column. Successive jumps replace the previous jump so Back returns
to the screen you were using.

Inline Markdown images load without selecting a different tab. On both
clients, a remote inline raster image uses the machine's `read_file`
`image` option and can be up to 16 MiB.

HTML opens as source. Tap **Open in browser** to view the current page
through the phone's loopback server. Only the HTML file is served, so use
inline styles, scripts and images for a self-contained preview.

### Active threads

Swipe right from the left edge of any phone screen to open the
[thread drawer](../mobile/rust/src/phone/drawer.rs). The panel follows your
finger in either direction. Release it to settle at the nearer edge, or
flick to finish in the direction of travel. Tapping outside or using Back
also closes it. An open dialog or sheet takes priority.

The dots in a conversation header, and beside the + of Projects, cover the same
active threads as the drawer, across all connected machines, projects and Lead chats. A machine
reached in several ways shows its threads once, by the way through the fewest machines; the
thread on screen stays as it was opened. The current
thread comes first. The header shows up to six dots and counts the rest
as +N. While the conversation's machine is being reached, directly or through another one,
the button stays, with a spinner in place of that machine's dots, and the drawer starts with a loading row
for each machine being reached, except one that was not reached when tried again. The button of
Projects does so for the same machines. Tap the dots to open the drawer. In the flat list the first rows
match the dots from left to right, followed by the threads counted in +N. A thread an agent
started is on a branch under the thread that started it instead, as a project is under its machine; so it is
on the list of threads of its project. It stands alone when that thread is not in the same list.
A long press on a thread, in the drawer or in a chat's own list, offers **Rename**, for closed threads
too and without opening the chat.
The + button starts a conversation in the current project or Lead chat.
Both stand at the right end of the header, with Artifacts. At its left end is the name of
the project, or of the machine behind the Lead's crown, cut short when there is no room.
A ring of dots that turns slowly is a thread whose agent goes on by itself once what it
waits for ends, which its conversation names at the end.
The dot of a Lead's thread has a golden border, and its title in the drawer is golden.
A Lead's chat has a touch of the same gold on its page, cards and accents, and a golden
title, to tell it from a project's. On a test machine, green takes the place of gold, and
a flask that of the crown, also while the phone connects to it again.

The drawer highlights the row of the current conversation in both the
flat list and grouped views. Its dot still shows the agent's status.
Tap × on a row to move that thread to Closed threads across
devices. The drawer stays open. Its agent stops, with the apps and terminals of its own
worktree, and the threads under it close with it, its `/btw` thread too; when any of them still
runs something, the phone says what and asks first. The row goes at once, before the machine
answers, and comes back when the phone has to ask or the thread could not close.
A project's own list shows its thirty newest closed threads, and adds thirty more each time its
end comes near; only the threads it shows have their changed files counted.
Tap a closed thread to read it: it stays closed, with a **Reopen** button in place of the
composer.

At the top, tap the folder to group by project, the computer
to group by machine, or the list icon to return to the flat list.
The choice lasts for the session. Project headings
include the machine name to distinguish projects with the same name.

The list includes Lead chats and projects on collapsed machines. It uses
the same host watches as Projects and the chat's idle timeout. Threads
running or awaiting approval on another device appear even before the phone
has opened them. There is no six-dot limit in the drawer. Selecting a thread
reuses its project chat when possible. Back from it goes to the threads of its chat, then to
Projects (from a Lead, by the list of its machine), whatever screen it was chosen from.

### Network

The [network screen](../mobile/rust/src/phone/network.rs), behind the button at the left of the header of Projects, draws
the desktop's graph ([view-ui](../crates/view-ui/src/network.rs)) from top to bottom. Nothing connects
to a phone: the parents it counts and can remove or block are those the machines added on the phone
say they have (`Request::WatchCallers`), the phone itself left out. A machine with an older code-code
says nothing of them, and machines reached through another are asked once they are connected.
Where the circles were put is kept with the profiles.

### In-app requests

The [banner](../mobile/rust/src/phone/notifications.rs) at the top of the
phone shows one pending request at a time across connected machines, once for a machine
reached in several ways.
It skips the conversation on screen. Leave the chat and any unanswered
request from it can show again.
Tap it to open the corresponding thread. Swipe up on the banner or tap the
close button to hide it without answering. The next pending request takes its place.

The [inbox](../mobile/rust/src/phone/inbox.rs), behind the bell on Projects, lists every
open request, the oldest first, those whose banner was hidden or passed too. A request
leaves it only once it is answered. Permissions are answered there; questions and plans
open in chat. The bell counts them. A line names the machines that are not connected, whose
requests are not listed. Android's Back sends Escape, which on the desktop skips a
question: on a phone it only leaves the chat.

Tool and file permissions offer **Allow once** and **Allow for session**
when the agent supports them. Tap the banner to inspect the full request
before deciding. Questions and plans always open in chat. Answering on
another device removes the request here too.

The Projects host watches subscribe to waiting threads only while they need
input. The phone retains their open requests without selecting the threads
or marking them read. Codex also asks questions without stopping for the
answer. Such a question is a request like the others, with its choices in
chat; it stays open after the turn, until it is answered, you send another
message or the agent says something after it.

### Notifications while the app is closed

The app does not listen in the background. A machine tells the phone through the ntfy app
([Phone notifications](mcp.md#phone-notifications), D-44). The
[section under the inbox](../mobile/rust/src/phone/ntfy.rs) offers to install it from Google Play
while no app opens `ntfy://` links (`can_launch_url`, the scheme named in the manifest's
`queries`). Once one does, it turns each connected machine's notifications on and opens
`ntfy://<server>/<topic>`, to which the app then subscribes. ntfy documents such links for Android
only, so an iPhone does not show the section.

The message's link `codecode://thread/<id>` starts the app or brings it back: the inbox shows
until a machine says it has the thread, which then [opens](../mobile/rust/src/phone/link.rs).
The first message, sent when the user turns them on, opens the inbox (`codecode://inbox`).
Android hands the link over through `GpuiDeepLink` and `onNewIntent`, iOS through GPUI's
`on_open_urls`. On a Galaxy S23, finding the app, turning a machine on and a message of high
priority worked; messages of the default priority did not arrive within
minutes. They keep that priority all the same, since a high one vibrates too long.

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
   key hints are hidden and the copy buttons always show. The floating composer
   grows from one to twelve lines above its attachment, model and send controls.
   The model picker opens in a bottom sheet. `ChatView::set_header_start`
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
   `gpui_platform::application()` (`gpui_platform_ios` 0.3.0, our GPUI version)
   with the device key in the Keychain (this device only: never synced, never restored onto another phone);
   [mobile/ios](../mobile/ios) holds its `Info.plist` and a `build.sh` for the
   simulator or a device. It needs a Mac with Xcode: GPUI's Metal shaders are
   built by `xcrun`, so no other system checks the entry. The phone's root
   keeps clear of the safe area and the keyboard (`Window::insets`) and tries
   the machines again when the window becomes active. **Android: built, on a
   phone untested**: [mobile/android](../mobile/android) runs the same app on
   [gpui-mobile](../mobile/android/gpui-mobile/VENDORED.md), GPUI's Android
   platform adapted to GPUI 0.3.0, as a NativeActivity
   with GPUI drawn by wgpu. `mobile/android/build.sh` builds the arm64 APK in
   Docker (SDK, NDK, Gradle and cargo-ndk stay in the image) into
   `mobile/android/dist`; the release workflow runs it too and attaches the APK
   to the release, signed with the key in the `ANDROID_DEBUG_KEYSTORE` secret. The device key is a 0600 file in the app's private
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
| Session | `code-code-remote-client`: handshake that tells another protocol (`Welcome::mismatch`, the warning on the machine's band; `Welcome::protocol`, so a tool on a thread's workspace, `Session::thread_tool`, is not asked of a code-code older than protocol 2, which checks it against where the thread works), requests by id, live project list, chats as length-prefixed streams, `ChatEnded` per chat, how busy the machine is (`Event::Load`, protocol 2, the bars on its band), and the live list of the machines added there, each reached by a session of its own through a tunnel in this one (`Session::connect_through`), at any depth, what `ssh` asks there on the way asked here (`TunnelAsks`, protocol 2) | A fake server; a real `code-code serve` through `--remote-stdio` ([tests/phone_client.rs](../tests/phone_client.rs)) |
| SSH | as the desktop reaches a machine: the running code-code at the port of its `remote.json` (a forwarded channel, as `ssh -W`), else russh exec of `code-code --remote-stdio` without a PTY; host key trusted first and pinned by fingerprint, Ed25519 device key added with the account's password once, stderr kept apart, exit 127 explained | A private OpenSSH `sshd` (`cargo test -p code-code-remote-client -- --ignored`) |
| Mobile Link | [machine.rs](../mobile/rust/src/machine.rs): chats open through whichever connection is up, waiting for one | The phone's chat tests over the scripted machine |
| Profiles and secrets | [profiles.rs](../mobile/rust/src/profiles.rs): metadata and the last place as JSON, written whole; the key in [secrets.rs](../mobile/rust/src/secrets.rs) (Keychain on iOS, a 0600 file elsewhere) | Unit tests |
| Screens | [phone](../mobile/rust/src/phone.rs) and its [stack of screens](../mobile/rust/src/phone/navigation.rs): Projects (the machines' bands and their projects, as the desktop's panel, each project with the dots of its chat's threads: the active ones the phone keeps for that chat, then those at work that the machine's host tells; a dot opens its thread; in the header, beside its +, the dots of the active threads of all the machines, which open the drawer; under them the machines that machine added, as bands of their own without Edit or Remove, connected through it once tapped), the same list of one machine alone, below its Lead, Add machine (grouped fields, also to edit one, from a long press on its band), a machine not online yet (its connection state, the link to approve the phone at when the machine gives one, the password once, or the password `ssh` asks for on the machine that added it, which shows by itself once the user connects to it, Edit, Trust for a changed host key, Forget; it leaves for the list it was opened from once the machine is online), folders (from a band's +), a project, opening on its chat's list of threads (a thread's dot opens its thread), a thread without the chat's Threads button (Back goes to the list; in a thread another one's agent started, the button in its place goes up to that one, a Lead's too, while the system's Back still goes to the list), where its title row says where it works (the Work in menu for a thread made with its project's commit pinned, as the machine proposes each new thread's workspace) with Artifacts in the header and icons under the composer for Explorer (with search), Changes, Run and Chat in the thread's workspace (the list of threads has the same icons, for the project's own folder, its Chat starting a thread), or Explorer and Run alone for a copy the machine runs another one's tests on, which has no chat (D-52), or, for a kind of project that has a tree or runs text (`KindLook::capabilities`, said as the machine connects; files alone from an older code-code), for its tree ([tree.rs](../mobile/rust/src/phone/project/data/tree.rs)) and its open documents, each a query over its results or a grid to edit ([documents.rs](../mobile/rust/src/phone/project/data/documents.rs)), a file with line numbers; a new thread whose project's plugin offers more than one place, or settings, asks where it works, then that place's settings, on a screen of the plugin's fields ([thread_form.rs](../mobile/rust/src/phone/thread_form.rs), the fields shared with adding a project in [form_fields.rs](../mobile/rust/src/phone/form_fields.rs)), and the machine sets it up before the chat makes it. The pages act where the thread shown works ([route.rs](../mobile/rust/src/phone/project/route.rs): loading while the machine hasn't said, the project's own files for the list of threads and for a thread working there or made before threads had workspaces, the thread's workspace, or nowhere, saying why); each tool names the revision of where the thread works it was made for, and the machine refuses it once the thread works elsewhere. Changing thread drops the pages' views and the Changes badge, and a count asked for the thread before is dropped | [Tapped through](../mobile/rust/src/phone/tests.rs) on a [scripted machine](../mobile/rust/src/scripted/machine.rs): a code-code inside the app that speaks the protocol with the scripted host behind `OpenChat`, which offers new threads what code-code's plugins would (a Git project's checkout and worktrees; the folder `notes` a sandbox asking its name) and refuses a thread's tool once the thread works elsewhere. New threads there need the scripted agent picked first in the model sheet, as the phone's default agent is not on that host |
| Recovery | Reconnect after 1 s doubling to 30 s, a machine reached through another once that one is back, watches restored on each connection, the chat's store reconnecting through the Link; a message waits in the phone's outbox (`outbox` in its folder) and is sent again under its name, which its host takes once (D-48); `Phone::resume` on foreground | A machine that hangs up |
| Review and run | Typed, bounded tools: `list_files` (one level at a time), `search_files` (200 matches), `get_git_changes` (metadata, of which only the rows on the screen are drawn, then a single patch on tap; its count alone for the badge; or a comparison with a branch or between a thread's checkpoints), `list_branches`, `revert_git_changes`, `read_file` (2000 lines per request), `get_status`, `set_run_options`, `start` and `restart` (not waiting for the build; under the debugger when asked), `stop`, `get_terminal_output` (200 lines, every 2 s while shown) | The scripted machine's tools |
| Data | [tools/data.rs](../mobile/rust/src/tools/data.rs): `get_tree` and `refresh_tree` (one level at a time), `run_tree_action` (the page goes to the document it `shows`), `list_views` (the documents open, named to the tools by their ids), `open_query`, `close_query`, `list_query_contexts`, `set_query_context`, `get_query` (with what its last run left), `set_query_text` (at each pause in typing, and before a run), `run_query` (answers after 20 s at most, then `get_query` every second until it ends), `cancel_query`, `get_view` (100 rows to show soon, then the rest 500 at a time, which editing and exporting wait for), `edit_view`, `get_view_changes`, `apply_view_changes`, `refresh_view`, `close_view` | [A scripted server](../mobile/rust/src/scripted/machine/server.rs) of two databases with a table each, whose queries succeed, fail or run until stopped, and whose rows are edited and applied |

`cargo run -p code-code-mobile --features preview --bin code-code-mobile-preview` shows it all
in a 390×844 window on the scripted machine, which asks for its password
the first time. `cargo run -p code-code-mobile --bin code-code-mobile -- <folder>`
runs the app on a desktop against real machines over SSH.

Left: running it on an Android phone, the Keystore there (above), building and running on an iPhone, the device checks
of step 1, the desktop → phone → desktop scenario on real machines,
toasts for the chat's notices, and Back on iOS. Android's Back arrives as
Escape. The phone handles it across the window even when nothing has focus.
An open dialog, sheet, menu or drawer closes first. Otherwise Back follows the
page header, from a thread to its list or up a folder in Explorer, then to the
screen below. On Projects a toast announces that a second Back within two
seconds closes the app.

Before distribution, still:

- The device checks: first sign-in, Explorer search, multiline chat,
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

[The workspace lockfile](../Cargo.lock) resolves GPUI Kit 1.2 and
`gpui-kit-material` 0.7 against official GPUI 0.3.0 on desktop and phones.
Check the platform and renderer with `cargo tree -i gpui` for each mobile target.
The phone passes keyboard actions through the input state. Android receives
them in `PlatformWindow::set_text_input_configuration`. The app uses Search
for queries, Done for single-line fields, Enter for the composer and Go for
passwords. Keep Go reserved for credentials on Android.

## What already works

| Existing code | Implication |
| --- | --- |
| [SSH connector](../crates/plugins/remote/src/connect.rs) and [relay](../crates/plugins/remote/src/relay.rs) | Desktop launches system SSH, probes the shell and can forward directly. On a phone use an embedded SSH library to run the fixed command `code-code --remote-stdio` without a PTY. The relay finds the existing engine or starts `code-code serve` and handles the loopback token on the computer. |
| [Protocol](../crates/remote-protocol/src/messages.rs) and [session](../crates/plugins/remote/src/server/session.rs) | The client can watch projects and open chat independently of `Attach`. The list includes only projects local to that computer. A machine added there is reached through a tunnel (`OpenTunnel`), which that computer makes with its own keys. |
| [Replica](../crates/plugins/remote/src/replica.rs) and [engine](../crates/core/Cargo.toml) | A desktop replica brings document, tree, terminal and debug state. Avoid its memory and network cost for chat and project lists. |
| [Chat adapter](../crates/chat/src/link.rs), [connection](../crates/agent-chat/connect/src/connection.rs) and [store](../crates/agent-chat/chat-ui/src/store.rs) | Reuse the framed stream conversion and `loft_client::Client::connect_over`. The current opener needs an `Ide`, the connector can spawn processes and the store owns GPUI entities. Keep the store and supply a mobile Link. |
| [Desktop theme](../crates/gui/src/theme.rs) and [chat view](../crates/gui/src/shell/chats/agent_chat.rs) | Share semantic colors, icons, message styles and terminology. Desktop panels, key bindings, hover menus and window state stay in the desktop app. |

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
⛬           [● ●] +       Add remote machine      api · Work PC
                          ‹                       ‹ Threads       ⋯
▭ ● Work PC   ⚇ +         ┌ Name   Work PC  ┐     Fix login
  ▣ api       main        │ Host   workpc   │     Agent response
  ▣ web       feature/a   └ Port   22       ┘     Code / tool details
▭ Buildbox  Offline       ┌ User   andrei   ┘     Review request
                          [   Add machine   ]     [Message…]   Send
                                                  Chat  Changes  Run
```

- The first screen is the desktop's Projects panel: each machine as a band (a
  green dot while online, otherwise what keeps it from being; its Lead and
  Open buttons), its projects under it with their tiles, or a line saying that none is
  open; tapping the band hides and shows them. The header
  has no title: the network is at its left, and its + adds
  a machine on a form of grouped fields, and the dots beside it open the drawer of the
  active threads. The list keeps its place while other screens are above it. A machine's
  Lead opens on its active thread used last, or on its list of threads when none is active.
  The Lead button's crown is golden (a green flask on a test machine), and filled as the dot of its thread that tells the most: a
  question for you first, then an agent at work, which pulses, an error, and what is unread. Back from
  a machine's Lead shows the list of that machine alone, as the desktop's panel follows
  the Lead: its name and a way back in the header, with the + that opens a project there.
  Another Back returns to all the machines. Connect to every machine, restore
  the last location. Removing a profile only forgets the connection. Going
  back never closes a project on the computer: a long press on its row does, with
  **Remove from code-code**, asking first as the desktop does, about its unsaved files when it has any.
- A machine's band shows its host, or the machine it is reached through. The
  phone connects to a machine another one added once its band is tapped; that
  machine signs in to it, with its own keys or with the password it asks the
  phone's user for, which it keeps in memory while its code-code runs. While it isn't online, it opens its
  screen: the link it wants the phone approved at, the password it asks for,
  a changed host key, why it isn't reachable, Edit, Forget. Online, it
  opens to Lead and its live project list. Lead uses `Welcome.home`
  and remains useful with zero projects. If home is missing, explain why Lead is
  unavailable. Project chat uses the remote `dir`, which may differ from the
  project file `path`. Treat both as opaque strings, including Windows paths.
- A project opens to its chat's list of threads. An open thread shows only navigation
  icons below the composer. The list, Explorer, Changes and Run (Data and Query on a SQL
  server) show a floating toolbar with Chat on the right. Opened from a thread, the pages
  act where it works and Chat returns to it; opened from the list, they act on the
  project's own folder, whatever branch is there, and Chat starts a new thread.
  Back in the conversation returns to the list. In Explorer, Back clears the search first, then goes up a
  folder and leaves the page from the project's top. Changes is the desktop's panel: a tree of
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
- “Open on Work PC” browses only that computer using `ListDirectory`,
  `CreateFolder` and `OpenProject`. Explain that opening changes the computer's project list.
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
   events. Preserve the draft in memory. Send messages again only under the
   name their host takes once (D-48), and never replay approvals or run commands
   automatically. Work continues on the computer.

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
  line there. Before the key, it asks to be let in with neither, as `ssh`
  does: Tailscale SSH knows the phone by its network address, and may first
  want it approved at a link, which the machine's screen shows.
  Test native signing interoperability early.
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
tail limits. Changes requests a unified diff with the selected file’s absolute
path. The preview shows up to 2000 lines and 512 KiB and warns when cut short.
Swipe sideways to read long paths, file lines and diffs. The − and + buttons
in the diff header adjust the number of unchanged lines on both sides of each
change. The app starts with three and remembers the selection for the session.
**View file** opens the full current file in the same workspace. Back returns
to the diff. The button is disabled for deleted files. The viewer fetches
2000 lines per request. Files use the desktop editor in read-only mode, with
the same language detection, syntax highlighting, line numbers and tab settings.
Changes uses the desktop unified diff component with Git’s requested context.
If a patch cannot be parsed, the read-only editor shows the raw patch.
Older machines that omit `context_lines` show the default patch without controls.
Check for effects on the desktop's active editor before using each tool. Add
build/run/stop only with a visible target and refreshed status. Leave editing and push delivery for separate decisions.

**Run toolbar.** Run has the desktop's toolbar: the chip with what runs and how,
which opens the plugin's run menu, then Run and Debug, or Restart and Stop while
something runs. Stepping and Continue are only on the desktop so far.

**Tests.** For a project with tests, a switch in the Run page's header shows them
([tests.rs](../mobile/rust/src/phone/project/run/tests.rs)), and a project with nothing to run opens on them. They have the layout
of the desktop's Tests tab, whose list, marks and words are shared ([test_runs](../crates/view-ui/src/test_runs.rs)).
Without Attach, the phone asks the computer for them with `project_tests` (`PROJECT_TESTS`), which is answered like a tool,
in a thread's workspace too, and which agents are not told of. It asks every two seconds, every second during a run, and only
for the tests that ended since. A test, and what a command printed, each have a screen.

**Interactive terminals.** Run lists shells and programs that accept input.
Tap a terminal to see its live grid, then tap the grid to bring up the keyboard.
Ctrl applies to the next key. Back leaves the process running and × closes it.
The phone and desktop share a PTY, including its dimensions and scroll position.
Use **Fit to screen** when another window has resized it. Protocol 2 adds
`WatchTerminal` for one tab, with incremental screen updates independent of
the desktop selection. The Run summary still reads the last 200 lines.
The Android keyboard sends committed text directly and keeps composition
in the IME. It disables suggestions and personalized learning for this view.

**First pull request.** Add the scripted Link and a narrow GPUI preview that
exercises the shared ChatView. Verify streaming, a tool call and a pending
approval in both layouts. Follow with Android NDK and macOS/Xcode builds in
separate CI jobs. Keep mobile SDKs out of the default desktop build.
