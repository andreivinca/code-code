# User guide

## Starting

```sh
code-code [path]            # the desktop app, or the terminal UI where there is no display
code-code desktop [path]    # the desktop app
code-code tui [path]        # the terminal UI, in this terminal
code-code serve [path]      # no UI, for agents, other machines and the phone, until Ctrl+C
code-code status            # what runs on this machine, and its projects
code-code stop              # stop it, with its terminals and apps
code-code update            # install the latest release
```

`path` is a solution, a project file or a folder to open; without it the projects of last time
are there.

One code-code runs on a machine, without a window, and the desktop, the terminal UI and the phone
show it. The first UI you open starts it when none runs.

- **Started by a UI,** it ends with the last one you close, with its terminals, builds and apps,
  even when that one is killed or its terminal goes away. Closing a UI asks first whether to save
  what is unsaved; a killed one cannot ask, so that is lost.
- **Started on its own,** with `code-code serve` (as a service, say) or by another machine or the
  phone that connected, the UIs show that one and leave it running, unsaved files too.
  `code-code stop` ends it. It refuses while files have unsaved changes, unless you add
  `--discard`.

The chats' agents run in a process apart (`agent-chat-host`), so they go on with their work either
way.

- **Shared by every UI:** the projects, the machines added, files' texts (unsaved ones too),
  terminals, builds, debugging and chats.
- **Each UI's own:** its panels and their sizes, the project it shows, its tabs and cursors.

On Linux there is also a headless install (`…-headless.tar.gz`), with `serve` and `tui` only,
which needs none of the desktop's libraries.

On Windows, type `code-code` in a terminal, not `code-code.exe`: that is `code-code.com`, which
stands beside it and which the shell waits for. The desktop app and `code-code serve` go on
without the terminal there.

Two commands are for agents' hooks: `code-code context [project]` prints what you have in front of
you as JSON, and `code-code hook post-edit` is a Claude Code PostToolUse hook that reports the
errors a file edit made.

## Folders with several projects

Open the repository with **Open Folder**. Explorer marks folders containing
.NET, Go, Node.js or Rust manifests or Makefiles with a project icon, including folders
inside other projects. Right-click a marked folder on desktop to open its
manifest. If several projects share a directory, the icon represents the
first match and the menu lists the manifests. On the phone, tap the folder
to browse its files.

The machine hosting the workspace discovers projects when it loads the folder.
It keeps the results in memory and watches for changes. Desktop **Refresh**
rebuilds the listing. On the phone, **Refresh** reads the current folder
from the host. Discovery alone doesn't start tools or change the project's
run configuration. To build or debug a nested project, open that folder or
solution directly.

## Make tasks

Open the folder containing the Makefile. On desktop, open the run menu and
choose **Make task**. Use **Search Make tasks…** for longer lists. On the
phone, open **Run** and tap **Make task** to filter the list. Selecting a
task saves it for that workspace. Press **Start** to run it in a terminal
on the host. F5 runs Make tasks without attaching a debugger.

The language plugin remains the default when it offers a run menu. In plain
folders code-code suggests `dev`, `run`, `start` or `up`, in that order.
**Build** uses `make build` when Make is selected and that target exists.
**Stop** ends the foreground process. To also run a shutdown command, select
**Make stop** before starting. Each task remembers its own choice, so
`dev` can use `down` and `dev-mt` can use `mt-down`. Restart waits for the
shutdown task to succeed. For detached services run the shutdown task directly.

The host reads the first available `GNUmakefile`, `makefile` or `Makefile`
in the open folder and watches for edits. Discovery never runs Make. It
lists up to 512 literal targets and `.PHONY` names from a regular UTF-8 file
up to 1 MiB. It skips includes, variable expansion and pattern rules.
Open a nested folder separately to use its own Makefile.

## Layout

- **Title bar:** `code-code` and the ☰ menu, above the left column (before the document
  tabs when its panels are all hidden), the open document tabs, the run toolbar, the solution
  name and the window buttons.
- **Lead** (far left): the machine's Lead, a chat with the coding agents that lead the work
  on that machine (Claude orchestrating the projects, say). They work in your home folder,
  whichever project is shown, and go on when projects close or the window does. Use the dots and **+** in the
  chat to switch Lead threads or start a new one. Closing the last active one shows the list
  of the Lead's threads, to open one again or start a new one. Click the crown on a machine’s row in
  Projects to open its Lead. **Back** at the top left of Projects returns to the parent
  machine and keeps the Lead panel visible or hidden as you left it.
  If the machine is unreachable, the Lead panel explains why and offers
  **Reconnect**. The crown at the
  left of the status bar, ☰ > View > Lead or Ctrl+Alt+`
  shows or hides the panel. Drag its right edge to resize.
- **Projects panel** (left): the open projects, each over its git branch. Drag its right edge to resize; the folder tree
  at the left of the status bar (or ☰ > View > Projects) shows or hides it. The robot icon
  just left of the thread dots in the title bar counts agents working or waiting for approval
  across connected machines, even when the panel is hidden. The box
  at its top narrows the list to the projects with the typed text in their name, path or
  branch, in every machine of the list. The list is a tree that follows the Lead: the
  projects of the machine whose Lead the Lead panel shows come first, under the
  **Projects** heading and search box, then each machine it added. A project's row shows
  its kind's icon, its name, and **Running** or **Building** while its program runs or
  builds; below it, a row for each active thread of its chat, with its dot and title,
  highlighted while the project shows it, and one that another thread's agent started on a
  branch under that thread. A machine's projects list theirs as soon as it is connected, without
  opening any of them, those an agent there started included. With the pointer over the project's row,
  **+** starts a new thread there. Clicking the project name shows the project's own files,
  hiding Chat if it is visible; the editor area and the other panels stay as they are, open or
  hidden, and the threads keep working. Showing Chat again resumes the project's last thread and
  workspace, even if the thread was closed. If there is no saved selection, Chat opens the most
  recently used thread or starts one if there is no history.
  A machine's row is a band with a
  computer icon, its name, whether it is online and the address it is reached at (and
  through which machine). Once it is connected, three bars take the icon's place: how much of its
  CPU, memory and disk (the one its home folder is on) is used, in that order, red above 85%; hover
  them for how much of each is used and a button to measure again, as on the phone. The machine
  measures itself every 30 seconds, and at once when you click them: they rise and
  fall until it is done. The panel's heading has the same bars for the machine whose projects
  come first: before **Projects** for this one, between **Back** and its name for another.
  The terminal UI and the phone show
  the same bars; tapped on the phone, they open a sheet with how much of each is used and a
  button to measure again. Its projects and the machines it added hang below it, further in, on the
  branches of a line down from its icon. A machine starts collapsed; click it to expand it, which connects to it
  and shows its projects (or says that none is open), then the machines it added, as deep as
  they go; click it again to collapse it; **Reconnect**
  shows on a machine gone offline. **+** (on the heading for the Lead's machine, on its row
  for another) opens a project there; the crown on a machine's row shows its Lead, and the
  list then starts at that machine, showing its first project unless one of its projects
  shows already. The crown is golden, and filled as the dot of that Lead's thread that tells
  the most: a question for you first, then an agent at work, which pulses, an error, and what
  is unread. On a [test machine](#tests) it is a green flask, which is also beside the heading when the list
  starts at one. A right click on a machine's row edits it, disconnects from it or removes it. While agents
  are at work, a bot beside the panel's heading counts them.
- **Chat panel** (right of the Projects panel): the chat with coding agents of the project
  shown. It follows the project: switching projects switches chats, and coming back finds
  the chat as it was left, like the project's tabs and terminals. The speech bubbles at the left
  of the status bar, ☰ > View > Chat or **View: Toggle Chat** show it or hide it for the project shown.
  The chat remembers the last thread you selected. When the panel is visible and no thread
  is selected, it starts a new one automatically. The header shows the thread title
  and where it works (the project folder or its own worktree).
  The dots in the title bar cover all open projects, even when the Projects panel is hidden
  or filtered, and the Leads of this machine and of those connected. The thread used last comes first,
  followed by the others in order of most recent activity; in the list, a thread another one's agent started
  is on a branch under that one. A Lead's thread has a golden border
  around its dot and a golden title, both green on a test machine; choosing it shows it in the Lead panel.
  Click the dots or choose **View: Switch Threads...** in the command palette to search
  by title, project or machine. Below the active threads, **Load more** shows six more
  closed threads at a time. Select one to read it: it stays closed, with the project's own files,
  and **Reopen** in place of the composer opens it again.
  A right click on a thread, here, in the Projects panel or in the Lead's list, renames it, whether it is open or
  closed and on whichever machine: type the new name in the box at the top of the window, then press **Enter**, or **Escape** to
  leave it as it was. It keeps the name you gave: none is made for it from its messages any more.
  Hold **Ctrl** and press **Tab** to cycle through active threads, in the order you last used them, or **Shift+Tab** to go
  backwards. Release **Ctrl** to open the highlighted thread or press **Escape** to cancel.
  Choose a thread to switch to its project and workspace. If Chat is hidden, it stays hidden,
  except for a closed thread, which has only its conversation to show.
  Press **Ctrl+N** or click **+** to the right of the dots to show Chat and start a thread
  in the project of the last thread you used, even after closing it. If that project is
  no longer open or you haven't used a thread yet, Chat uses the current project.
  Before sending the first message, click the machine and project above the working
  folder to switch projects. Click a machine to show or hide its open projects.
  Search by machine or project name, even in collapsed groups. Use **↑** and **↓**
  to move through the results and **Enter** to choose a project. Your draft and
  attachments follow you to the chosen project. On the phone, tap the machine and
  project to open **Choose project** from the bottom of the screen. Search across
  connected machines or expand a machine and tap a project. Back dismisses the
  picker and keeps the original draft.
  A thread becomes active when started or reopened, or when its agent starts working.
  A yellow dot means the agent is waiting
  for you, a pulsing dot means it is working, blue marks an unread result, and a hollow dot
  means idle. A ring of dots that turns slowly means the agent ended its turn but goes on by itself
  once something ends: a command or a subagent it left in the background, or a thread it sent work to.
  Hovering the thread says what it waits for. A hollow dot with something still running, as a server
  Codex left on, means the agent does not wait for it; Claude Code goes on after everything it leaves in the background,
  a server too, so its ring turns until that ends. When the system asks for reduced motion, the ring stays still. To close a thread without deleting it, click **×** in the menu or hover over
  the thread in **Projects** and click **×** on the right. Its agent stops, and so do the apps,
  terminals and language server of its own worktree; the conversation and the files stay, and
  **Reopen** under the conversation starts them again. The threads on branches under
  it, those it started and its `/btw` thread, close with it. If any of them still runs something,
  or has an unsaved file in its own worktree, code-code says what and asks first. The thread leaves the
  lists at once, on another machine too, and comes back when it has to ask or could not close it. Closing the selected thread
  shows the active thread you used last in the same project, or, after the project's last one, the
  first in the menu, with its project. Closing the last active thread of all hides Chat. **Close idle** removes idle threads across
  projects and keeps the selected thread, agents that are working or waiting for you,
  threads something still runs in, and the threads those are under.
  The host's
  connection shows only while it is being made or made again. Pick the agent and model
  below the composer. A new thread starts with the agent, model and permission mode you last
  picked on that machine, in any project and from the desktop, the phone or the terminal, even
  after a restart, and with the effort you last picked in that chat for that model. The ring beside the model
  fills as the agent's context does; click it for the thread's **Usage**: the context window (with
  Claude and Kiro, unfold it for what fills it) and **Compact now**, the limits of your plan and
  when they reset (shown for the agents that report them: Claude, Codex and Antigravity), and the thread's tokens and cost.
  If your Codex account has early limit resets, **Reset** uses one after you confirm; Claude's
  resets and offers are on claude.ai, which it links. `/usage` opens the same, and in the terminal so does the circle
  after the permission mode.
  Attach files and images (up to 20 MB each; files other than images may be of any size when the agent
  works on this computer, which reads them where they are), type `/` for the agent's commands and `@` for
  files; Enter sends, queued while the agent works, Ctrl+Enter steers the running turn,
  Ctrl+. stops it, Ctrl+F finds in the conversation. Approvals and questions come in the
  conversation. A question Codex asks without stopping stays open after its turn; your answer goes to
  it as a message. The agents run in agent-chat's host (`agent-chat-host`, beside code-code) on
  the project's machine, in its folder, and go on with the panel hidden or the window
  closed. Each agent gets code-code's MCP server without registering it, and its calls act on
  the chat's project unless they name another. A file the agent names, or one in the changed files under a turn, opens in the editor;
  that card's **Open diff** shows what that turn edited in the project's Changes tab, as
  choosing it among the **Past Turns** there does, with its first file selected and its diff open. A subagent's row opens it in a tab of the terminal panel: its prompt,
  the tools it ran, its messages and its report, live while it works; closing the tab
  leaves it running. A thread the agent started in code-code shows as a card with its status;
  clicking it opens that thread, in its own project's chat. The agent goes on by itself when that
  thread is done, after a message that starts with `[code-code, not the user]`; stopping an agent
  while it works stops the threads it started too. What an agent leaves running when its turn ends
  (a server, a long build) shows under its answer: **Waiting on** when the agent goes on by itself
  once it ends, as Claude Code does, **Still running** when it does not, as Codex. Click it, or the
  Artifacts button, for the **Background tasks**: how long each has run, a button that stops it, and
  a click on its name opens its command in the conversation, where what Codex's prints comes as it
  runs. Codex also leaves running the command it waited for when you stop its turn. A queued message's pencil puts it back in the composer to edit.
  The chat's own commands are the same in the window, on the phone and in the terminal: `/new` starts a thread, `/threads` lists them,
  `/model`, `/effort` and `/mode` choose how the agent runs, `/usage`, `/diff` and `/artifacts` show what
  their buttons do, `/rename` and a name names the thread (as a right click on it in a list does, or a long press on the phone), `/reconnect` starts the agent again on the next message.
  `/btw` and a question asks it on the side: it goes to a thread of its own, listed under this one,
  which starts as a fork that knows the conversation so far, while the agent here goes on undisturbed. Every
  other `/btw` from the same thread goes to that same side thread, and `/btw` alone only shows it. It
  works in the same folder, with the same agent and permissions; what happens in the main thread
  after it was made it only knows when its agent reads it there.
  Each message shows when you wrote it, and each reply when it was done. One that waited in the queue keeps that time, and tells the
  agent it was written while it still worked, before you saw how its turn ended.
  A message shows as soon as you send it, on this computer or a remote machine, and its checks say
  how far it is: none while it is still here, one grey once it was sent, two grey once the machine
  has it and it waits in the queue (point at them: **Queued**), two blue once the agent took it. In a conversation that is compacted
  first because it sat idle, the message keeps two grey checks meanwhile: **Stop** then stops only the
  compacting, and the message goes as it is; press it again to stop the agent. Without a connection it waits
  here, also after a restart of code-code, and goes by itself, in the order you wrote, when the
  machine is back; until then you can edit or remove it under its text. One the machine refuses stays,
  with the reason and **Send again**. When the connection ends just as a message goes to a machine whose
  code-code is older than this one, nobody can tell whether it arrived: it asks you to look before you send
  it again. Deleting a thread deletes what waited for it here; closing one does not, and the message opens it
  again. Drag its right edge to resize.
- **Images in chat** appear as thumbnails below the tools that read them, even when
  you collapse the step or turn. Click one to open the gallery. Use the arrow keys
  to move between images, `+` and `-` to zoom, and `0` to fit the image. Pictures
  attached to the same message also open together.
- **Threads in workspaces of their own**: in a Git project, **+** starts a thread that works in
  the project itself, on the branch its checkout is on. The branch icon and name
  in the thread's top row open the **Work in** menu. Until the first message, choose **Existing local checkout** or
  **Worktree**, which is a new worktree of the thread's own, named already, on a new branch made
  from the commit the project's checkout was at when you pressed **+**, without your uncommitted
  changes. Choosing it makes the worktree then, under that name; while it is being made the
  project says so in place of its editors. Hovering **Worktree** opens the repository's other
  worktrees beside the menu, with a search on top: choosing one has the thread work there, on the
  branch it has, which nothing switches. Until its first message the thread can move again,
  and a worktree it leaves stays as it is; once it sent one, where it works is read-only.
  **Branch**, below, lists the repository's branches, with a search: while the thread isn't
  working, choosing one switches its folder to it as `git switch` does, forcing nothing (Git
  refuses when uncommitted changes would be lost). For a local thread that is the project's
  checkout, so your files and its other local threads' switch too; a branch checked out
  elsewhere is greyed out, since Git checks a branch out in one place at a time. A worktree not
  made yet is made on the branch chosen, in place of a new one. Once the thread has started,
  its agent is told of the switch with its next message. Each name and branch in the menu has
  a button that copies it. A branch switch is refused while an agent works in that checkout
  (any thread's), and a message sent while the switch runs is refused, to send again. Once made, the project shows that worktree whenever
  the chat shows the thread, with its own tabs, terminals and Changes; two threads working in
  the same worktree share its tabs and unsaved edits. Switching threads keeps each one's
  unsaved edits and running apps, and clicking the project in the Projects panel shows its own
  files again. While a thread's workspace opens, a notice appears in the editor area.
  With the editors hidden, it appears in the right panel or above the status bar if both
  are hidden. Choose **Open Original** to show the project's own files instead. If the
  workspace cannot open, the notice explains why and offers **Retry** and **Open Original**.
  What the chat opens for a thread (a file, Changes, a subagent, a command to run) opens in the
  workspace that thread works in, whatever the project shows; if the chat shows another thread
  by then, nothing opens. A thread's changed-file count is of the checkout it works in, so the
  project's local threads show the same count. Other projects' plugins say what their threads
  work in: when a plugin offers more than one place, or settings to fill in, **+** asks where,
  then the place's settings (a SQL server's thread gets a session of its own, a sandbox asks
  its name), refusing a required field left empty; **Cancel** makes no thread. Worktrees are
  kept under the chat's home folder (`~/.agent-chat/worktrees`) and never deleted by
  code-code. A remote project's threads work the same way: its machine says what they can work
  in and keeps their worktrees.
- **Editor** (center) with the **terminal panel** below it: the project's terminals, which run
  where the project runs. The code icon (`</>`) at the right end of the status bar, ☰ > View >
  Editor Area or **View: Toggle Editor Area** hides the two, document tabs and all: the left
  column then takes their width, its last panel (the Chat, say) widening, and the right panel
  keeps its own. Opening a file (clicking it in the Solution Explorer, a file an agent names,
  a search result) or a terminal shows them again.
- **Solution Explorer** (right), with Search and Changes. The files icon at the right end of the
  status bar, ☰ > View > Right Panel or Ctrl+Alt+B shows or hides it; showing one of its tabs
  (Ctrl+Shift+E, Ctrl+Shift+F, Ctrl+Shift+G) shows it too.
- **Changes** lists the files git sees changed; its tab shows how many. The List / Tree
  switcher beside Refresh shows them in their folders or one after the other, each with its
  folder beside its name; the choice is remembered. Click a file for its diff; an image shows
  as its picture, as from the Explorer. Right-click a file and **Reveal in Explorer** to select
  it in the Solution Explorer, its folders opened. Right-click a file, or a folder for every file in it,
  and **Revert** to undo its changes once you
  confirm: it goes back to its last commit, and a new file is deleted.
- The button at the top of **Changes** chooses since when: the last commit, where the checkout
  left another branch (**Branch Diff**), the start of the selected thread, its last turn or one
  of its **Past Turns**. **Thread Changes** lists the files the thread's turns edited, each with
  its diff in every one of them. Only the changes since the last commit can be reverted.
- The first time, the Projects panel, the Chat and the Solution Explorer show; the Lead and the
  editor area are hidden, and the editor area shows once a file opens.
- The layout is remembered: which panels are shown or hidden (the editor area too), their
  widths and heights, and the right panel's tab. Each project remembers whether its bottom panel was shown.
- **Status bar:** purple when idle, orange while building or running. Its left part, under
  the left column, has a toggle for the Lead, the Projects panel and the Chat panel (lit
  while the panel shows) and the MCP server's port; the rest shows the cursor
  position, line endings and encoding of the active file, then the toggles of the editor
  area and the right panel, lit while they show. When a newer code-code has been released, it
  shows **Update available** with the release's version. On Windows a click downloads the
  release's installer, then **Restart to update** closes code-code (asking to save unsaved
  files first), installs the release and opens code-code again; nothing is downloaded or
  installed until you click. Elsewhere, and for a release without an installer, a click opens
  the release's page. From a terminal, `code-code update` does the same: it downloads the
  installer and starts it.
- **Errors** show in the bottom right corner until you dismiss them with their **×**: a file
  that cannot be opened or saved, a build or debugger that cannot start, a branch git refuses.
  A machine whose code-code speaks another protocol
  (an update changed what the two say to each other) connects all the same; its row says
  **Other version**, and what one says that the other doesn't know fails. The same error
  shown again replaces the one already there.

## Projects

- **+** in the Projects panel adds a project: **Open .net Solution...** opens a `.sln`, `.slnx` or
  project file as a .NET project; **Open Folder...** opens a folder with a `package.json` as a
  Node.js package, one with a `go.mod` or `go.work` as a Go module, one with a `Cargo.toml` as a
  Cargo package or workspace, and any other folder as a folder project.
  Ctrl+Shift+O and ☰ > File > Open .net Solution open a solution too.
- A folder project has its files (in the **Explorer**, without `.git` and what git ignores),
  git branches and changes, search and terminals; build, run, debug and go to definition are
  for .NET projects, Node.js packages, Go modules and Cargo packages.
- A Node.js package's **Explorer** also leaves out `node_modules`. While one is listed,
  code-code installs, once, the JavaScript debugger (js-debug, downloaded) and the TypeScript
  language server (TypeScript 7, with npm). They need Node.js and npm on the `PATH`.
- While a Go module is listed, code-code installs, once, the Go debugger (Delve) and the Go
  language server (gopls), both with `go install`; they need Go on the `PATH` (or in its usual
  install folder). The **Explorer** leaves out `vendor` and what git ignores.
- While a Cargo package is listed, code-code installs, once, the Rust debugger (CodeLLDB,
  downloaded) and, with rustup, rust-analyzer. The **Explorer** leaves out `target`.
- While a .NET project is listed, code-code installs what it needs in the background, once:
  the debugger (netcoredbg) and Microsoft's C# language server. The language server needs the
  .NET SDK (`dotnet` on the `PATH`).
- Click a project to switch to it. Everything is per project: open files, terminals, running
  apps, Solution Explorer, configuration and startup selection. Switching never stops anything.
  Clicking a project's row or pressing its number key shows the project's original files and
  hides Chat; showing Chat again restores the last thread's workspace.
- Under each name: each active thread of the project's chat,
  as its header shows them (pulsing while it works, orange while it waits for you, blue when it
  finished unread, white for the thread the chat shows, hollow when idle), then each other
  thread working in the project's folder. Hover a thread's row for its whole title; click it
  to open it in the project's chat. The thread each project showed is remembered, even after a
  restart. A dot on the right means
  unsaved changes. Right-click for Remove Project, Copy Full Path, Open Containing Folder.
  On the phone, long-press a project for **Remove from code-code**.
- Closing a project asks first: about its unsaved files when it has any, wherever they are
  (the project's own files, its threads' worktrees or sessions, or the machine it is on),
  naming where, with **Save All**, **Don't Save** and **Cancel**; otherwise whether to close
  it. Then its processes stop. When a file you chose to save cannot be saved, nothing closes,
  and the same holds for closing the window. **Don't Save** discards only what you were
  asked about: when a file changed while the question was open, nothing closes and an error
  says so; close the project again to answer for it.

### SQL servers

- **+** in the Projects panel > **Add SQL Server...** adds a PostgreSQL or Microsoft SQL Server
  server from its connection string, as your application has it: a PostgreSQL URL
  (`postgres://user:password@host:5432/database?sslmode=require`), libpq's `host=... user=...`,
  or a `Key=Value;` list of ADO.NET, SqlClient or Npgsql (`Server=tcp:host,1433;User Id=sa;...`).
  **Advanced** shows its parts as fields instead: host, port (5432 or 1433 when empty), user,
  password, the database to open by default, and encryption (when the server offers it,
  required, or off; **Trust the server's certificate** for a self-signed one). What the
  connection string names wins; the fields give the rest. **Test Connection** tries it first.
  The server is listed with the projects. Its settings are kept in code-code's configuration folder, the
  password in a file of its own only you can read.
- Right-click a server in the Projects panel > **Edit...** changes its name, connection string
  (shown without the password) or the fields under **Advanced**. **Save** opens the server again
  with them, in its chat threads' own sessions too; its open tabs close.
- Selecting a server shows its **Databases** in the right panel, in place of the Explorer: each
  database's tables, views, procedures and functions, a table's columns, keys and indexes, read
  when first opened. **+** opens a new query, the arrow reads the tree again. The search over
  it shows the items read so far whose name holds what you type, and the items over them.
- Right-click an item for what it does: on a table, **Select Top 1000 Rows** (also a double
  click), **Edit Top 200 Rows**, **Design**, **New Query**, **Script as CREATE / SELECT / INSERT /
  UPDATE / DELETE**; on a view, Select Top, Design, New Query and Script as CREATE / SELECT; on a
  procedure or function, **Modify** (its source, as `CREATE OR ALTER` on SQL Server) and Script as EXECUTE /
  SELECT. Select Top opens a query named after the table (`dbo.Customers · Top 1000.sql`), Edit Top a
  grid (`dbo.Customers · Edit Top 200`); doing either again while its tab is open shows that tab.
- A query is a tab that is never saved; closing it drops it. The bar over it picks the database
  it runs in, from those the server has when its menu opens. **Run** at the top (F5 or Ctrl+Enter) runs the selection when there is one, else
  all of it: PostgreSQL statement by statement, SQL Server batch by batch (split at `GO` lines);
  the run stops at the first error. **Stop** at the top asks the server to stop it. Typing
  offers keywords, tables, views, functions and the columns of the tables the query names;
  after a table's name or alias and a dot, that table's columns.
- Results open under the query, in its own tab: a grid per result (its first 5000 rows) and
  **Messages** (rows affected, the server's notices, the error), as tabs. Drag the line between
  the query and its results to resize them; the X at the end of their tabs closes them. Running
  the query again replaces them. A SQL server has no terminals, so no bottom panel. **Export** over a grid saves its rows as **CSV**, **JSON** (an object per
  row) or **Text**: the columns aligned, each name underlined with dashes as wide as its
  longest value, then the row count, as SQL Server Management Studio's Results to Text.
- In a grid, click a row's number to select the row; Shift+click (or Shift+Up/Down) selects
  the rows in between, Ctrl+click adds a row or takes it out, Ctrl+A selects them all.
  Ctrl+C (or **Copy**) copies the selected rows, their cells separated by tabs, or the cell
  when no row is selected; **Copy with Headers** puts the column names first.
- **Edit Top 200 Rows** opens a grid you edit in place: double-click, Enter or F2 types in a
  cell, Ctrl+0 (or **Set to NULL**) makes it NULL, Delete deletes the selected rows, **Add Row** adds one
  and selects it; Escape gives it up, before it is applied (while you type in a cell, the first
  Escape gives up only what you typed).
  Ctrl+V (or **Paste**) puts copied rows, from a grid or a spreadsheet, over the selected row and
  the ones after it, adding rows past the last; `NULL` leaves a cell without a value, and columns
  the server fills in (an identity) are skipped. With only a cell selected, a row with fewer cells
  than the table has columns starts there, and a text without tabs goes in that cell.
  Changed cells are yellow, new rows green, deleted rows red until applied. **Apply** runs the
  changes in one transaction, all or none, each finding its row by the primary key (a table
  without one is read-only); the statements icon opens them as a query first; **Revert** drops
  them. **Design** shows a table's columns the same way: change a name, type, nullability or
  default, add or delete columns, then apply.
- On the phone, a thread of a server's chat has **Data** and **Query** in place of Explorer,
  Changes and Run: the tree, and the documents open in the thread's own session, with those its
  agent opened. A query shows over its results, with the same **Export**; the grids of **Edit
  Top 200 Rows** and **Design** are edited and applied there too: double-tap a cell to type in
  it, or long-press it for its menu. **…** lists the open documents and closes the one shown. The
  computer's code-code must be as new as the phone's app; with an older one the phone shows the
  pages of files, or asks you to update it.
- Agents do all of it with the MCP tools `create_project`, `get_tree`, `run_tree_action`,
  `get_query`, `set_query_text`, `run_query`, `edit_view` and `apply_view_changes` (see the MCP
  reference).

### Other machines

- **+** in the Projects panel's header > **Add Remote code-code Machine...** (while the panel
  shows this machine; also in ☰ > File and the command palette) adds another machine's code-code: pick one used before, a `Host` of
  `~/.ssh/config`, or type `user@host`. The Lead panel then shows its Lead, and the
  Projects panel its projects, which follow the ones it has open (a project it opens joins
  the list, one it closes leaves it). Click **Back** in the Projects header to return to this machine.
- Right-click a machine's row > **Edit...** to change the address it is reached at (its IP
  changed, say). It connects there first, then takes the machine's place in the list; on the
  phone, long-press the machine for its name, host, port and user. **Remove** takes it out of the
  list; what runs there goes on. Both work the same for a machine another machine added, however
  deep: the machine that added it makes the change, so its address is the one that machine uses.
- Right-click a connected machine's row > **Disconnect** (on the phone, long-press it) to end the
  connection to it and to the machines behind it. It stays in the list, and nothing connects to it again
  until you click it, show its Lead or open one of its projects. What runs there goes on.
- **Network:** the button right of `code-code` in the title bar says how many parents this machine
  has: machines and phones connected to it. It opens a graph of the machines: this one, its parents
  (blue, with a ring), those it added and those they added, each with its projects. The arrow on a line goes from the machine that connects to the one it connects to; two that
  connect to each other have one each way. Drag a circle to move it; a
  machine takes its projects along, and everything stays where you put it. Click a parent to
  **Remove** it, which takes this machine out of its list until it is added there again, or to **Block**
  its connection, which ends it and refuses it until you press Unblock. Only the connection to this machine is
  blocked: the other machine stays in the graph with its other connections, and the blocked one is a red line with a
  sign. The panel at the left lists the parents and the blocked connections with the same buttons; on the phone the
  blocked ones are at the bottom of the graph. Blocking does not take its ssh
  access away, and those that reach this machine through it stay connected. A parent with an older code-code can only be blocked.
  The phone has the same button at the top left of its first screen. Nothing connects to a phone, so there the
  parents are those of the machines added on it, and their menu says which machine each entry is for.
- The machines another machine added show under it, with their own Lead buttons: go on to their Leads and projects as far as they go. That machine's code-code
  connects to them for you, so it needs to reach them, not this one. When one asks it for a password, you
  are asked here; the machine in between keeps it in memory, as it does its own. On the phone they show
  under it too: tap one to connect to it. Asking for the password needs a code-code from this version on at both ends.
- **+** on a machine's row has that machine's plugins' entries (**Open .net Solution...**), as
  they know its projects, and **Open Folder...**; the entry picked browses that machine's folders, as VS Code's
  remote Open Folder does: the box holds the folder's path, typing after it narrows its
  entries, and an edited path (`/tmp`, `E:`) goes to that folder, or opens the file. The
  plugin's project files (a solution) come first, or **Open this folder** and **New folder...**,
  which asks for a name, creates the folder there and shows it, to open; `..` is last. On the
  phone, **New folder…** is under **Open this folder**. For this computer, the system's own
  dialog makes new folders.
  Its **Add SQL Server...** adds a server to that machine as if added there: **Test
  Connection** connects from that machine, and the server's settings and password are kept
  there. **Edit...** on such a server changes it there.
- code-code reaches the machine with `ssh`, like VS Code's Remote-SSH. When code-code runs
  there, it connects to that one; nothing needs to be on
  the machine's `PATH`. When none runs, it starts one without a window, which keeps running:
  that needs `code-code` on the machine's `PATH`, or the palette asks where it is
  (`C:\Tools\code-code\code-code.exe`) and the machine's projects remember it.
- Keys of `~/.ssh` work without a question. When the machine asks for a password (a Windows
  machine with Microsoft Entra accounts, say), or whether to trust its key the first time, the
  palette asks in its own box; the password is typed hidden, and Escape cancels. It is kept in memory while code-code runs,
  for the connections made again and the pages of apps there that open here, and never saved. An Entra account is typed as ssh
  takes it, for example `AzureAD\first.last@machine`.
- The project, terminals, builds, apps and debugger run on the other machine. Each client
  keeps its own file tabs, order, active file, cursor and navigation history. Switching,
  moving and closing tabs take effect locally. Even offline you can switch between
  loaded files, type in them and close saved tabs. New files and saves require a
  connection to the machine. Update both ends to protocol 2 for independent tabs. An older desktop
  connection still shares the host's tabs.
- Open the same file on two desktops to see the same text, including unsaved edits.
  Closing a tab leaves the other desktop's copy open. A conflicting edit during close
  keeps the file open so you can review it. Save All and builds still save the workspace.
- When the connection is lost, the status bar turns amber and says why, and the project
  connects again by itself once the machine can be reached, with its tabs, terminals and
  Changes, and the caret where it was. It waits at most 30 seconds between attempts;
  **Reconnect** in the chat, or a click on the project, tries at once. A network that goes
  away silently is noticed within about a minute. What you typed meanwhile stays in the
  editor, unsaved, and goes to the machine then. When the file changed there in the
  meantime, the text there stays and a message says so. When the machine's code-code was
  started again, its terminals are gone, and queries come back without their results.
- When the debugger stops, the client that started it opens the source at the stopped
  line. An agent can also use `open_file` to show a particular line and column.
- Starting code-code connects only to the machine the panels showed last; each other remote
  project connects the first time you click it. When the project shown last was a remote one,
  code-code starts on a local project (or the start page) instead.
- Under its name the panel shows the machine, with **(connecting)** or **(offline)** while it
  is not reached. Closing it closes it on that machine, as the list is that machine's.
- The Lead panel says while that machine's Lead is being reached; when it is out of reach,
  **Reconnect** tries again.
- A terminal both machines show has one size: the window that showed it last sizes it. The
  other one shows **Fit to This Window**, which sizes it for that window again.
- Open Containing Folder is not offered for its files, which are not on this machine.

## Solution Explorer

- Ctrl+Shift+E focuses the file tree. Click a file to preview it.
  Double-click it, or select it with the arrow keys and press Enter, to open it and focus the editor.
- Startup projects are shown in bold.
- Right-click a project: Set as Startup Project, Build, Edit Project File, Open Folder in File
  Explorer, Add File, Add Folder, Paste, Open in Terminal. Right-click a folder: Add File, Add
  Folder, Paste, Rename, Delete, Copy Full Path, Open in Terminal (a new terminal in that
  folder). Right-click a file: Open, Copy, Save As, Rename, Delete, Copy Full
  Path, Open Containing Folder.
- **Save As...** asks where to write a copy of the file, as last saved, on this computer. It
  also brings over a file of up to 16 MiB of a project on another machine.
- Delete (the Delete key) asks first, then deletes the file or folder permanently (not to the
  recycle bin) and closes its open editors.
- Rename (F2) and Add File / Add Folder turn the row into a text box, as in Visual Studio: Enter
  or clicking elsewhere takes the name, Escape cancels. Open files and breakpoints follow a
  rename; a new file opens in the editor.
- Copy (Ctrl+C) a file, then Paste (Ctrl+V) into a folder or project. A name already in use
  becomes `Name - Copy.ext`.
- Drag a file or folder onto a folder or project to move it there (onto a file: into that file's
  folder). Open files and breakpoints go with it.
- ← in the header (Ctrl+[) selects the active file in the tree; ↻ rescans.
- The tree follows changes made by other tools automatically.

## Editor

- Tabs show a folder hint when two files share a name (for example several `Program.cs`).
- **●** on a tab means unsaved changes. Middle-click or **✕** closes a tab; right-click for
  Close, Close All But This, Copy Full Path, Open Containing Folder.
- Drag a tab onto another tab to move it there; the project remembers the order.
- Files changed on disk reload automatically unless you have unsaved edits in them.
- An image (PNG, JPEG, GIF, WebP, BMP, ICO, TIFF) opens as a picture in its tab, centered and
  made smaller to fit; it is shown again when the file changes. Double-click it to open it in
  the system's default image viewer (not for a remote project's images). An SVG file opens
  as its picture too, with a Source / Preview switch above it, as a Markdown file has:
  **Source** edits its text in the editor, and the picture follows the edits.
- Markdown opens in **Preview** on desktop and [mobile](mobile.md#file-previews).
  File links open in the document's workspace. The preview loads relative images from
  the document's folder and its subfolders, including in remote projects.
- Ctrl+F opens the find bar above the file, with the selection as the query: Enter and
  Shift+Enter go to the next and previous match, **Aa** matches case, Escape closes it.
  Ctrl+H (or its replace button) adds the replace row: Enter or **Replace** replaces the
  current match, **Replace All** every one.
  A file's changes (a diff tab) have the same find bar, without replacing: it finds the text
  in the lines the diff shows.
- In C# files of a .NET project: F12, Ctrl+click or right-click > Go to Definition jumps to
  where a symbol is defined, in any file of the solution; framework types open as decompiled
  source. This comes from Microsoft's Roslyn language server (the `roslyn-language-server` .NET
  tool), which starts with the first C# file you open and loads the solution in the background
  (the status bar says when it is ready). code-code uses the one on the `PATH` if you installed
  it as a global tool, else installs it with `dotnet tool install` into
  `%LOCALAPPDATA%\code-code` on Windows or `~/.local/share/code-code` on Linux.
- Wherever Go to Definition works, a row above each type and member (class, interface,
  struct, enum, method, function, constructor, property, event) says how many places use it
  (`3 references`), as Visual Studio's CodeLens does; fields and locals have none. The counts
  appear once the language server has loaded the project and follow your edits, after a
  short pause. Clicking the count, or the eye beside it, lists every place that uses the
  symbol with the text of its line; type to filter, Enter or a click opens it. Shift+F12
  lists the references of the symbol at the caret the same way.
- While a project's language server starts, loads the project or indexes its code, the status
  bar says where it is, left of the caret position (`Rust: Indexing 45% · 12/30 (serde)`),
  for the project shown; it goes away once the server has settled.
- The language server also finds errors as the code changes. The editor does not underline
  them yet; agents read them over MCP (`get_diagnostics`) right after a change, instead of
  building. For that the server is told of the files that change on the disk and of saves, so
  saving a Rust file runs `cargo check` in the background, as rust-analyzer does in other
  editors (the status bar says `Rust: cargo check` meanwhile).

## Run toolbar

The toolbar is there for .NET projects, Node.js packages, Go modules and Cargo packages. Its
chip says what runs and how, for example `Api  https · Debug`; its menu chooses all of it. For a .NET project:

| In the chip's menu | Purpose |
| --- | --- |
| Startup | A `.slnLaunch` profile (several projects) or a single startable project |
| Launch profile | For a single project with several: its `launchSettings.json` profile (http, https, …) |
| Configuration | Debug, Release, … from the solution |

For a Node.js package the chip shows the script and the package manager (`dev  npm`), and the
menu lists the `package.json` scripts. Run starts the script with the package manager, after
`install` when the package has dependencies and no `node_modules`; Build runs the `build`
script. Without a choice, F5 runs `dev`, `start`, `serve` or `watch`, the first there is.

For a Go module the menu lists its `main` packages (**Startup**) and **Configuration**: Debug
builds without optimizations, so the debugger sees every variable; Release is a plain
`go build`. Run builds the package with `go build`, then runs it in the module folder; Build
builds every package of the module (`go build ./...`), and a folder's context menu builds the
packages under it. Without a choice, F5 runs the module's own `main` package, else the first.
Right-click a folder with a `main` package and choose **Set as Startup Package** to choose it;
the startup package is in bold.

For a Cargo package or workspace the menu lists its binaries and examples (**Startup**) and
**Configuration** (Debug, Release: `cargo build --release`). Run builds the program with
`cargo build`, then runs it in the project folder; Build builds the whole workspace, and a
package folder's context menu builds that package. Without a choice, F5 runs the binary of the
package in the opened folder, else the first binary. Right-click a program's `main.rs` (or an
example's file) and choose **Set as Startup Program** to choose it. Cargo has no Rebuild: run
`cargo clean` in a terminal, then Build.

The buttons next to it show what can be done now:

| Button | When | Purpose |
| --- | --- | --- |
| ▶ Run | Nothing runs | Build the startup projects, then run each in its own terminal tab (Ctrl+F5) |
| 🐞 Debug | Nothing runs | The same, under the debugger (F5) |
| ⏸ Break All / ▶ Continue, Step Over / Into / Out | Debugging | Pause the apps, or go on; step while paused |
| ↻ Restart | Building or running | Stop, then start the same way again |
| ■ Stop | Building or running | End the build and every started process |

After a failed build, double-click an error line in the Build tab to jump to it.

### Tests

The **Tests** tab of the right panel lists the project's tests, by package, class or file, and runs them.
Tests that need no build are found when the tab opens. For the others there is a button:
**Build and Find Tests** for Rust, .NET and Go, **Install and Find Tests** for a Node.js package whose
dependencies are missing. With Jest and `node --test` only the files show until they run once; then their tests
join the list. ↻ finds them again, after you wrote new ones. **Run Tests** runs them all, and
**Run** on a row, which shows under the mouse, only that group or test.

The arrow beside **Run Tests** lists the commands that can run them: first the project's usual one, then yours. Click one
to use it from now on. **Add Config** turns into an input: type a command and press Enter, and it is added and chosen;
Escape gives up. ✎ changes one of yours the same way, and the bin deletes it. They are kept with the project, and
the one chosen is also what an agent runs when it names no command.

Once something ran, the tab shows that run, with only the tests it ran. The **All Tests** bar above it opens the whole
list, to run something else, and closes it again; ↻, at its end, opens it too, and running anything closes it.

While a run goes on, a spinner beside the tab's name says so, also while another tab shows, and the list marks each test
as it ends, with those that failed first. Click a test to open it in
a tab of the editor area: how it ended, what it printed, a link to the line where it failed, and a button that runs only
that test. The tab stays on its test and shows how it ends each time it runs. Stop ends the run; **Run Again**
repeats it, and **Run These Again** only the tests that failed. Under how a run stands are the machine it runs on and when it ended. The runs that ended are listed below, each
with the same buttons; click one to see its tests. The one shown is marked there, and the last one is the first. **Show Output**, beside how a run stands, opens what its command printed in a tab of the editor area, which follows
the command while it goes on, and then the runs that come after it. Closing that tab leaves the run as it is.

An agent tests the project with code-code's `run_tests`, and its runs show in the same tab. It rests
meanwhile, and goes on by itself once the run ended, with the report in its thread. Stopping or closing that thread stops its
runs. What you run yourself wakes no agent. One run goes on at a time on a machine; the others wait for their turn.

**On the phone** the tests are on the project's **Run** page: the flask at its top shows them, with a spinner while they run, and the
triangle the program that runs. They are laid out as on the computer. Tap a test to see its details, and long-press one, or its group, to run only
that. The flask is not there for a project without tests, or when code-code on the computer is older.

**On another machine.** A long run need not load your computer, and another system can be tested too:

1. Make a machine a test machine: right-click its row in the Projects panel (long-press it on the phone) >
   **Use as Test Machine**, or, on that machine, **Tests: Use as Test Machine** in the command palette. It stays a
   normal code-code, with its own projects and Lead. Its Lead has a green flask instead of the golden crown, and the
   Lead's chat is green on the phone. In the network's graph it is green, with a flask.
2. Choose it at the top of the **Tests** tab, where the machine the tests run on shows. **Project host** is the one the
   project is on: **(local)** when you sit at it, else with its name, as in **(boxdev)**. A test machine can be one
   added here or one of those behind it; one shows once it is connected. Each project keeps the machine its tests ran on last, also when an agent
   ran them there. Once that machine is removed, or is a test machine no longer, **Project host** is chosen again.

The files go there as they are when you start the run, also those not committed, without what Git ignores. For a project not in
Git, its build folders (`bin`, `obj`, `node_modules`...) stay out. The first time takes longest: then only what changed is
sent. The machine needs the project's tools (Rust, .NET, Go, Node.js). If it cannot be reached, the run
does not start, and nothing runs here in its place.

On the test machine, each project tested shows in the Projects panel with a green flask, over the branch and the computer
it came from. It has its files and its Tests tab, and no chat. Edits made there are lost at the next run. **Build
and Find Tests** still builds on the project's own machine.

The copy stays there for the next run, which then sends and builds only what changed. To free the machine, click the broom
beside a run that was there, in the **Tests** tab here or on the phone: it deletes the copy with what its builds left in it, and
the brooms of that machine's runs go. The runs stay in the list. **Remove Project**, on the copy's row in the Projects
panel, does the same.

code-code reads the tests of these commands; of any other it shows how it ended and its output:

| Project | Command | Notes |
| --- | --- | --- |
| Rust | `cargo test --workspace --no-fail-fast` | |
| .NET | `dotnet test` on the solution | xUnit, NUnit and MSTest. When `global.json` chooses Microsoft.Testing.Platform, only the whole run can be repeated |
| Go | `go test -json ./...` | Another `go test` is read only with `-json`. Subtests are listed once they run |
| Node.js | the package's `test` script | With Jest, Vitest, Mocha or `node --test`. Missing dependencies are installed first. Of Jest and `node --test` only the files are listed before they run |

## Debugging

- F5 runs the apps under [netcoredbg](https://github.com/Samsung/netcoredbg); Ctrl+F5 runs them
  without it. code-code looks for netcoredbg in a `netcoredbg` folder next to it (the release
  packages ship it there), then on the `PATH`. When it finds none, it is downloaded once a .NET
  project is listed (or by the first F5) (a few
  MB, with the `curl` and `tar` that Windows 10+ and Linux have) into
  `%LOCALAPPDATA%\code-code` on Windows or `~/.local/share/code-code` on Linux.
- Click the margin left of the line numbers, or press F9, to toggle a breakpoint. Breakpoints move
  with their lines as you edit, and are remembered per solution.
- When an app stops (a breakpoint, a step, Break All, or an exception its own code does not
  handle), the editor opens at the statement, highlighted, and the **Debug** tab of the terminal
  panel shows the paused app. The small tabs at its bottom switch between the **Call Stack**, the
  **Locals** and **Watch**. Click a frame to see its statement, locals and watch values; click a
  variable with an arrow to expand its members.
- When several apps are paused, the panel shows the one that paused last. Continue and the steps
  act on that app only; once it goes on or ends, the panel and the editor show the next one that
  is still paused.
- In **Watch**, type a C# expression and press Enter to watch it; it is evaluated in the chosen
  frame every time the app pauses. Hover a watch and click its cross to remove it. Watches are
  remembered per solution.
- An app's tab shows its output as the debugger reports it, so it takes no keyboard input.
  ASP.NET apps also log to the debugger, so each log line can appear twice.
- A Node.js package's script runs under js-debug instead, downloaded the first time (a few MB)
  into the same folder; it runs on Node.js. Every Node.js process the script starts (npm
  itself, then the app) is debugged, and pauses on exceptions nothing catches. Breakpoints in
  TypeScript work through the source maps the build writes. In **Watch**, expressions are
  JavaScript.
- A Go program runs under Delve, installed the first time with `go install` into the same
  folder. In **Watch**, expressions are Go.
- A Rust program runs under CodeLLDB, downloaded the first time (about 40 MB) into the same
  folder. It pauses on panics. **Locals** shows the frame's variables (not statics, globals or
  registers), with Rust's own formatting of `Vec`, `String` and the like; in **Watch**,
  expressions are LLDB's (`total * 2`, `v[0]`). A breakpoint on a line that a macro such as
  `println!` spreads over several places can stop on that line more than once.

## Terminals

- **+** opens a new shell in the solution folder (PowerShell 7 if installed, otherwise Windows
  PowerShell; `$SHELL` elsewhere).
- F5 adds a **Build** tab and one tab per started app. The icon is green while it runs and red
  if it exited with an error.
- Drag a terminal's tab onto another tab of the same panel to move it there.
- Drag to select text; double-click selects a word, triple-click a line, Shift+click extends the
  selection. Dragging past the top or bottom scrolls. Ctrl+C copies while text is selected
  (otherwise it interrupts the program), Ctrl+Shift+C always copies. What a program itself copies
  (`vim`, `tmux`) reaches the clipboard only from a terminal of this machine, not a remote one.
- Ctrl+V pastes. When the clipboard holds an image and no text (a screenshot), the image is
  saved as a file where the terminal runs (on the remote machine for a remote project) and its
  path is pasted, which Codex and Claude Code take as the image. Scroll with the wheel or the
  scrollbar on the right. Typing `exit` closes a shell tab.

## Keyboard shortcuts

The first of these go around the whole app, in the window and [in a terminal](#in-a-terminal)
alike:

| Keys | Action |
| --- | --- |
| Alt+M / Alt+P / Alt+C | Go to the Lead / Projects / Chat |
| Alt+E / Alt+T / Alt+R | Go to the editor / terminals / right panel |
| Alt+H / Alt+J / Alt+K / Alt+L | Go to the panel to the left / below / above / to the right |
| Alt+Shift+H / J / K / L | Resize the panel with the keyboard: its edge moves left / down / up / right |
| Alt+1 … Alt+9 | Show that project of the machine |
| Alt+X, F1 or Ctrl+Shift+P | Command palette: run any command by name; each shows its key |
| Alt+S | List the active threads of every project, to go to one |
| Alt+N or Ctrl+N | Start a new thread |
| Alt+Shift+T | New terminal |
| Ctrl+PageDown / Ctrl+PageUp | Next / previous tab of the panel with the keyboard: its terminals, the right panel's tabs, or the documents |

Going to a hidden panel shows it; going to the one that has the keyboard already hides it. In
Projects, Up and Down choose a row, Enter shows it, and Left and Right fold and unfold what is
under it. On macOS hold Ctrl+Option instead of Alt for the letters, as Option types characters.

In the window there are also:

| Keys | Action |
| --- | --- |
| F5 | Start under the debugger, or Continue when paused |
| Ctrl+F5 | Start without debugging |
| Shift+F5 | Stop |
| Ctrl+Shift+F5 | Restart |
| F9 | Toggle breakpoint |
| F12 / Ctrl+click | Go to definition (C#) |
| Shift+F12 | Find all references of the symbol at the caret |
| F10 / F11 / Shift+F11 | Step over / into / out |
| Ctrl+Shift+B | Build solution |
| Ctrl+S / Ctrl+Shift+S | Save / Save all |
| Ctrl+O / Ctrl+Shift+O | Open file / Open solution |
| Ctrl+P | Go to File: fuzzy search the solution's files |
| Ctrl+F | Find (and replace) in the current file |
| Ctrl+Shift+F | Search in all the solution's files |
| F4 / Shift+F4 | Next / previous search result |
| Ctrl+Shift+E / Ctrl+Shift+G | Show Solution Explorer / Changes (git) |
| Ctrl+F4 | Close tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous active thread |
| Alt+Left / Alt+Right | Back / forward through the current project's editor locations |
| Alt, held | Number the chosen machine's projects on their tiles, for Alt+1 … Alt+9; at first it is the shown project's machine |
| Alt+Up / Alt+Down | While Alt is held: choose the previous / next machine of the Projects panel, expanding it |
| Ctrl+` / Ctrl+Shift+` | Toggle terminal panel / New terminal |
| Ctrl+Alt+B | Show or hide the right panel (Solution Explorer, Search, Changes, Tests) |
| Ctrl+[ | Select the active file in Solution Explorer |
| F2, Ctrl+C, Ctrl+V, Delete | In Solution Explorer: rename, copy a file, paste it, delete |
| F5 / Ctrl+Enter | In a query: execute the selection, or all of it |
| Enter or F2, Ctrl+0, Delete, Ctrl+C | In a grid: edit the cell, set it to NULL, delete the selected rows, copy them (or the cell) |
| Ctrl+V, Escape | In a grid you edit: paste rows or a cell, give up the selected added row |
| Shift+click, Ctrl+click, Shift+Up/Down, Ctrl+A | In a grid: select rows from the last one clicked, add or take out a row, extend, select all |

On macOS, Cmd replaces Ctrl for the Ctrl-letter shortcuts.

## In a terminal

`code-code tui` shows code-code in the terminal it is started from, over ssh too: the Lead,
Projects, Chat, the documents over the terminals, and Explorer, Search and Changes, laid out as
in the window. It needs a terminal with a mouse and, to look the same, true color. On the screen of
a Linux machine without a desktop it has 16 colors, chosen near these, and no mouse; the
console's font lacks some of the icons. On Windows, use Windows Terminal: what is
copied may not reach the clipboard from the older console window.

- **Keys:** the ones [for the whole app](#keyboard-shortcuts) work here too, the Alt+arrows go to
  the panel beside as Alt+H/J/K/L do, and Alt+Shift+Left/Right goes back and forward. Alt+G puts a
  letter or two on everything that can be clicked, the buttons under a chat's message too: type them
  to click it. Shift+F10 or the Menu key opens the menu of the row selected.
- **Panels:** click a panel's icon in the status bar (lit while it shows; under
  the pointer the bar says which panel it is and its key) to hide or show it; Alt+T or Alt+`` ` `` does that for
  the terminals.
  While a machine cannot be reached the bar is amber and says **Offline**, and a notice in the
  bottom right corner says why.
  The panel with the keyboard has a violet shade. Drag the line between two panels to resize
  them, or move it with Alt+Shift+H/J/K/L: the edge right of the panel with the keyboard, the left
  one for the last panel, or the one between the documents and the terminals. In a terminal too narrow for all of them, the
  ones needed least give way.
- **Everything else** is where the window has it: Alt+X or F1 lists every command with its key,
  a right click opens a menu, and F5, F9, F10 and F11 debug. A terminal gets every key but the
  ones with Alt above, Ctrl+Shift+P/F/E/G/S/B, Ctrl+PageUp/PageDown and Ctrl+Tab.
- **Threads of every project:** the dots in the title bar stand for the active threads of all
  projects and Leads, the one used last first and those over six counted (`+4`). A ring in gold is
  a Lead's (in green, a test machine's), and one that turns is a thread that goes on by itself once what it waits for ends, which
  the list names. Click them, or press Alt+S, to list the active threads and under them the closed ones,
  search both and go to one. A thread an agent started is on a branch under the one that started
  it. A closed one only shows its conversation, till **Reopen** under it, or Enter, opens it again.
  **Load more** shows older closed threads, Delete or × closes an
  active one, which leaves the list at once and comes back when something of it still runs, to ask
  first, and **Close idle** closes all that
  are neither shown nor at work and run nothing. A right click on a thread, in any list that has it,
  renames it. **+** starts a
  thread in the project shown. How many agents work is said before the dots.
- **Projects:** each project's active threads hang under it, those an agent started under the one
  that started them, and a machine's projects under the
  machine. A free line sets the projects apart while they all fit. Enter, or a click, shows one's files
  and hides Chat, as on the desktop; Alt+C shows its chat again, at its last thread. Delete closes
  it, N on a project starts a thread, and / searches the
  projects. The row under the pointer, or selected, has **+** (new thread). `*`
  after a name means unsaved changes, and two letters say what kind of project it is (`Rs`, `C#`). A machine's crown, or a test machine's green flask, shows its Lead.
- **Adding projects:** **+** at the top of the Projects panel, or on a machine's row, has the
  window's entries: Open .net Solution, Open Folder, [Add SQL Server](#sql-servers) and, for this
  computer, Add Remote code-code Machine. With no system dialog to pick a file in, type its path or
  choose along it; **New folder...** makes one in the folder shown. Ctrl+O takes any project's. In a form, Tab or the arrows go from field to field,
  Left and Right change a choice, Space ticks a box or opens a list, Enter submits and Esc cancels.
  A right click on a project or machine edits or removes it, and moves a project up or down.
- **SQL servers:** the databases show in place of the Explorer. Right and Left open and close an
  item, Enter or a double click does what a double click does in the window (a table's first rows),
  / searches, R reads the tree again, and a right click has the rest. In a query, F5 or Ctrl+Enter runs it,
  or what is selected of it; click **Database** over it to choose where. F6 or a click goes to
  the results and F6 or Esc back. Editing a table's rows and exporting are only in the window for now.
- **Chat:** Enter sends, Shift+Enter or Ctrl+J starts a new line, Ctrl+Enter sends now rather
  than after the turn, Esc stops the agent. `/` lists the commands and `@` the files; paste a
  picture's path to attach it. `/btw` and a question asks it in a side thread, as in the window. Ctrl+T lists the chat's threads, Alt+S (or Ctrl+Tab) those of every
  project and Lead, and Shift+Tab chooses what the agent may do. When the agent asks for
  something, the number of an answer or the arrows and Enter give it, and Tab goes between the
  question and the message. Drag over the conversation to copy from it.
- **Chat header:** beside the thread's name is where it works, as in the window: **⎇** with the
  branch of the project's files, or its worktree. Click it to switch the branch while the agent
  does not work and, until the first message, to choose a worktree or the project's files. In a
  list opened from there, Esc goes back. **▤** with a number, or `/artifacts`, lists the changed
  files, the artifacts, the images of the agent's replies, what the agent left running in the
  background (Delete, or its ×, stops it), the subagents and the threads the agent
  started, each counted, as the window's Artifacts button does: choosing an artifact copies its address, to open in the browser of your
  computer, choosing an image copies its path, choosing a subagent shows it in the
  conversation, and choosing a thread shows it in its project's chat, as its row in the
  conversation does.
- **Copying** asks the terminal to do it (OSC 52), which some must be told to allow. A middle or
  right click pastes what was copied in code-code; your terminal's own paste works too.
- **Beside the desktop** on the same machine, both show the same projects, texts, terminals and
  chats, each in a layout of its own ([Starting](#starting)). Ctrl+Q leaves the terminal UI
  only.

## Phone inbox

The phone lists what the agents of all your machines ask behind the bell on its first screen, for
as long as it waits: approve what they want to run there, and tap a question to answer it in its
chat. It hears of them while code-code is open on the phone.

To hear of them while code-code is closed too, on an Android phone:

1. Open the bell. Under the list, **Install ntfy** opens the free [ntfy](https://ntfy.sh) app in
   Google Play.
2. Back in code-code, tap **Turn on** beside each machine whose agents you want to hear of. The
   ntfy app opens, listening to that machine.

On an iPhone, install ntfy, ask an agent to turn on phone notifications and subscribe in ntfy to
the address it gives you.

A message comes when an agent has waited 30 seconds for you, so none comes for what you answer at
the computer. It says only that an agent waits; tap it to open the thread. code-code has to run on
the machine. If messages come late, turn on **Instant delivery** for the machine in the ntfy app: it
then stays connected, with a notification of its own. **☰ > File > Phone Notifications** opens the machine's settings: set `enabled` to
`false` to turn them off, or put your own ntfy server's `address` there, with its access `token` if
it asks for one. Keep the address to yourself: who knows it can read the messages and send others.

## ☰ menu

- **File:** Open .net Solution, Add Remote code-code Machine, Open File, Save, Save All, Close
  Solution, Copy MCP Server URL, Open Agent Instructions, Open Project Memory (the notes the
  project's agents share: read, change or delete them there), Phone Notifications
  ([above](#phone-inbox)).
- **View:** Terminal, New Terminal, Lead, Projects, Right Panel, Sync with Active
  Document.
- **Build:** Build Solution, Rebuild Solution, Build Startup Projects.
- **Debug:** Start / Continue, Start Without Debugging, Stop, Restart, Break All, Step Over,
  Step Into, Step Out, Toggle Breakpoint.
- **Check for Updates:** asks GitHub for the latest release now; the status bar says whether
  one is newer (click the answer to hide it). code-code also checks at startup and every 6
  hours. It only tells you; download the new version from the release's page.
