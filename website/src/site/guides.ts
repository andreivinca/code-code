import {
  Blocks,
  BookOpen,
  Braces,
  Bug,
  Database,
  Download,
  FileCode2,
  GitBranch,
  Keyboard,
  LayoutGrid,
  MessagesSquare,
  Monitor,
  Smartphone,
  Plug,
  Terminal,
  HelpCircle,
  Wrench,
  type LucideIcon,
} from "lucide-react";
import type { PreviewMode } from "./Preview";
export const repo = "https://github.com/andreivinca/code-code";
export type Topic = {
  id: string;
  title: string;
  icon: LucideIcon;
  summary: string;
  steps?: [string, string, string?][];
  demo?: PreviewMode;
};
export const intro: Topic[] = [
  {
    id: "overview",
    title: "Overview",
    icon: LayoutGrid,
    summary: "Explore the IDE and try the interactive demo.",
  },
  {
    id: "download",
    title: "Download",
    icon: Download,
    summary: "Choose a package for your operating system and processor.",
  },
  {
    id: "quickstart",
    title: "Quick start",
    icon: BookOpen,
    summary:
      "Open your first project, run it and switch to another workspace without stopping the first one.",
    steps: [
      [
        "Install the app and your tools",
        "Pick a package on the Download page. Install Git and the toolchain for your project. For this walkthrough, use the .NET SDK and create a small console app in a new directory.",
        "dotnet new console -o HelloOrbit",
      ],
      [
        "Open the project",
        "In Projects, select + → Open .net Solution and pick HelloOrbit.csproj inside HelloOrbit. To open it from a terminal with code-code on your PATH, run the command below.",
        "code-code HelloOrbit/HelloOrbit.csproj",
      ],
      [
        "Find a file and run the app",
        "Press Ctrl+P, type Program.cs and press Enter. Change the greeting and save with Ctrl+S. Press Ctrl+F5 to build and run. Look for your greeting in the output tab below the editor.",
      ],
      [
        "Pause on a line",
        "Put the cursor on Console.WriteLine and press F9, then F5. The debugger highlights the statement before it runs. Select Locals to inspect the current frame. Press F5 again to finish.",
      ],
      [
        "Open a second project",
        "Choose + → Open Folder and select another repository. Click HelloOrbit in Projects to return to Program.cs. Your tabs and breakpoint are still there.",
      ],
    ],
    demo: "debug",
  },
];
export const guides: Topic[] = [
  {
    id: "projects",
    title: "Projects & layout",
    icon: Blocks,
    summary:
      "Each project keeps its own files, terminals, run configuration and agent threads.",
    steps: [
      [
        "Open a solution or folder",
        "Click + in the Projects header. Choose Open .net Solution for a .sln, .slnx or .NET project file. Choose Open Folder for a directory containing package.json, go.mod, go.work or Cargo.toml. Other directories open as folder projects.",
      ],
      [
        "Add a database or remote machine",
        "Use Add SQL Server for PostgreSQL or Microsoft SQL Server. To connect over SSH, choose Add Remote code-code Machine. This option appears in the local Projects list. If the header shows a remote host, use Back to return to your computer.",
      ],
      [
        "Navigate a monorepo",
        "Open the repository root as a folder. Explorer marks directories containing manifests or Makefiles. Right-click a marked folder to pick a manifest. Open the nested project directly to build or debug it.",
      ],
      [
        "Arrange your workspace",
        "Use the three buttons at the left of the status bar for Lead, Projects and Chat. The two on the right control the editor area and right panel. Drag a divider to give a pane more room.",
      ],
      [
        "Switch without stopping",
        "Hold Alt to see project numbers. Press Alt+1 through Alt+9 to switch. Running programs and terminals stay with their project. Reopening the IDE restores your projects, tabs and breakpoints.",
      ],
      [
        "Try the sample projects",
        "In the demo, the + menu previews the desktop commands. Click a project name to switch. Choose Orbit.dotNet.Api to inspect a breakpoint or Orbit SQL to run a query. Click a machine’s crown to see its Lead and projects.",
      ],
    ],
    demo: "workspace",
  },
  {
    id: "editor",
    title: "Editor & search",
    icon: FileCode2,
    summary:
      "Jump from a filename to a symbol, follow its references and search across the project.",
    steps: [
      [
        "Open a file quickly",
        "Press Ctrl+P and type part of a filename. Press Enter to open the match. Ctrl+[ reveals the current file in Explorer. Use Alt+Left and Alt+Right to revisit editor locations.",
      ],
      [
        "Follow a symbol",
        "Put the caret on a symbol and press F12 to open its definition. Shift+F12 lists references. For C#, you can also follow definitions into decompiled framework source.",
      ],
      [
        "Find and replace",
        "Ctrl+F searches the current file. Ctrl+H shows the replace row. Select text first to use it as the initial query. For a project-wide search, use Ctrl+Shift+F and move between results with F4 and Shift+F4.",
      ],
      [
        "Check language tools",
        "The IDE uses Roslyn for C#, TypeScript for JavaScript and TypeScript, gopls for Go and rust-analyzer for Rust. On first use, allow time for setup. If navigation is missing, check your toolchain and reopen the project at its manifest.",
      ],
    ],
    demo: "workspace",
  },
  {
    id: "languages",
    title: "Build & run",
    icon: Braces,
    summary:
      "Choose what to run in the toolbar above the editor. Ctrl+Shift+B builds, Ctrl+F5 runs and F5 starts debugging.",
    steps: [
      [
        ".NET solutions",
        "Install the .NET SDK. Pick a startup project or a .slnLaunch profile and choose the launch settings. The Build tab shows compilation output. Each started app gets its own tab.",
      ],
      [
        "Node.js packages",
        "Install Node.js and npm. Open the folder containing package.json and choose a script in the run toolbar. The IDE uses the packageManager field or lockfile to select npm, pnpm, yarn or bun. Build runs the build script.",
      ],
      [
        "Go modules",
        "Install Go and open the folder containing go.mod or go.work. Pick a main package and Debug or Release. Build checks all packages. Select a compiler error to open its source location.",
      ],
      [
        "Rust workspaces",
        "Install Rust with rustup. Open the Cargo.toml directory, select a binary or example, then choose Debug or Release. Build the workspace or a single package. Compiler errors and warnings link to the source.",
      ],
      [
        "Make tasks",
        "Open a folder containing a Makefile. In the run menu select Make task, pick a target and press Start. F5 runs Make tasks without attaching a debugger. Choose Make stop to pair a shutdown target with a task.",
      ],
    ],
  },
  {
    id: "debugging",
    title: "Debugging",
    icon: Bug,
    summary:
      "Pause a running app, inspect variables and step through a request. Try the example with Orbit.dotNet.Api below.",
    steps: [
      [
        "Set a breakpoint",
        "Click the margin beside a line number or press F9 on an executable statement. Press F5. For an API, send a request to the endpoint so execution reaches your breakpoint.",
      ],
      [
        "Inspect the paused frame",
        "Open Debug beside Terminal. Call Stack lists the route to the current statement. Select a frame, then open Locals and expand a variable to inspect its members.",
      ],
      [
        "Watch an expression",
        "In Watch, enter an expression and press Enter. In the demo, try stations.Length or stations[1].Name. In the desktop app the debugger evaluates the expression in the selected frame each time execution pauses.",
      ],
      [
        "Step through the code",
        "F10 steps over a call. F11 steps into it and Shift+F11 steps out. F5 continues, Shift+F5 stops and Ctrl+Shift+F5 restarts the session.",
      ],
      [
        "Match the debugger to the project",
        "The IDE uses netcoredbg for .NET, js-debug for Node.js, Delve for Go and CodeLLDB for Rust. For TypeScript breakpoints, enable source maps in the build. Rust pauses on panics.",
      ],
    ],
    demo: "debug",
  },
  {
    id: "agents",
    title: "Coding agents",
    icon: MessagesSquare,
    summary:
      "Keep conversations with Claude Code, Codex and other agents alongside the files they change.",
    steps: [
      [
        "Start a thread",
        "Select a project, open Chat from the status bar and click + beside the dots in the title bar. Choose an available agent and model below the composer. The agent runs on the machine that hosts your project.",
      ],
      [
        "Choose where edits go",
        "In a Git project, open the branch menu before sending the first message. Use Existing local checkout for the current files or Worktree for an isolated branch and checkout.",
      ],
      [
        "Give the agent context",
        "Type @ to mention files or / to browse commands. Attach a file or image, then press Enter. While the agent works, Enter queues another message, Ctrl+Enter steers the current turn and Ctrl+. stops it.",
      ],
      [
        "Review the result",
        "Answer questions and approvals in the conversation. Click a file in a response to inspect it. Open diff takes you to Changes for a review of the edits.",
      ],
      [
        "Move between conversations",
        "Click the dots in the title bar to search across projects. On desktop, hold Ctrl and tap Tab to cycle active threads. Release Ctrl to open the highlighted thread. Use Lead for a conversation at the machine level.",
      ],
    ],
    demo: "chat",
  },
  {
    id: "git",
    title: "Git & worktrees",
    icon: GitBranch,
    summary:
      "Review edits in context and keep parallel tasks in separate checkouts.",
    steps: [
      [
        "Inspect working changes",
        "Open a Git repository and press Ctrl+Shift+G. Select a changed file to compare it with HEAD. Ctrl+F searches the diff.",
      ],
      [
        "Switch branches or checkouts",
        "Click the branch name in the status bar to search branches and worktrees. Open a different worktree as another project to keep both sets of files available.",
      ],
      [
        "Separate an agent task",
        "Start a new chat. Before sending your request, click the branch name in the thread header and select Worktree. Give the task its own branch and review its changes there.",
      ],
      [
        "Discard a change deliberately",
        "Right-click a changed file or folder and choose Revert only when you want to discard its edits. Reverting a new file deletes it. Review the diff first.",
      ],
    ],
  },
  {
    id: "terminal",
    title: "Terminal & CLI",
    icon: Terminal,
    summary:
      "Run shells alongside build output and open workspaces from the command line.",
    steps: [
      [
        "Open a shell",
        "Press Ctrl+` to toggle the terminal and Ctrl+Shift+` for a new shell in the project directory. On Windows this opens PowerShell. Other systems use $SHELL.",
      ],
      [
        "Work with output",
        "Drag to select text. Ctrl+C copies a selection or interrupts the process when nothing is selected. Ctrl+Shift+C always copies. Double-click a build error to open the file at the reported line.",
      ],
      [
        "Open the current directory",
        "With code-code on PATH, run this inside your repository. Running code-code without a path restores your previous projects.",
        "code-code .",
      ],
      [
        "Read the current context",
        "Print the project and editor context as JSON for a script or agent hook.",
        "code-code context",
      ],
      [
        "Start without a window",
        "Run a workspace as a service for MCP clients. Press Ctrl+C in the terminal to stop it.",
        "code-code serve .",
      ],
    ],
  },
  {
    id: "remote",
    title: "Remote machines",
    icon: Monitor,
    summary:
      "Work with files, builds, terminals and agents on another machine over SSH.",
    steps: [
      [
        "Prepare the host",
        "Install code-code and agent-chat-host together on the remote computer. Check that you can connect over SSH with your usual account. Start the desktop app there or run the service in the repository.",
        "code-code serve .",
      ],
      [
        "Connect from Projects",
        "On your computer select Projects → + → Add Remote code-code Machine. Pick a saved host, a Host from your SSH configuration or enter user@host.",
      ],
      [
        "Open a remote project",
        "Click + on the machine’s row. Open Folder and Open .net Solution browse files on that host. Add SQL Server connects from the remote machine and saves the settings there. The toolchain and agent also run on that host.",
      ],
      [
        "Open a machine’s Lead",
        "Click the crown beside a machine to open its Lead and see its projects. In the demo, try dev@observatory and ops@relay. Click Back in the Projects header to return to the parent machine. Lead stays open or hidden as you left it.",
      ],
    ],
    demo: "chat",
  },
  {
    id: "mobile",
    title: "Android companion",
    icon: Smartphone,
    summary:
      "Continue an agent thread on your phone and review the files it changed on your computer.",
    steps: [
      [
        "Prepare the workspace",
        "Open a project on a computer that your phone can reach over SSH. Leave code-code running on the computer. Install the Android APK from the Download page.",
      ],
      [
        "Add your computer",
        "On the Projects screen, tap +. Enter a recognizable name, the host name or IP address, the SSH port and your user name. Tap Add machine and complete the connection prompts.",
      ],
      [
        "Continue a conversation",
        "Select the project, open Threads and choose the conversation you started on desktop. Send a follow-up or review a pending question. The agent runs on the computer.",
      ],
      [
        "Review the edits",
        "Open Changes and tap a changed file to inspect the diff. Return to the conversation to ask for a revision. Switch back to the desktop project to continue in the editor.",
      ],
    ],
  },
  {
    id: "sql",
    title: "SQL databases",
    icon: Database,
    summary:
      "Connect to PostgreSQL or Microsoft SQL Server from the Projects panel.",
    steps: [
      [
        "Add a server",
        "In Projects, select + → Add SQL Server. Use the + on a remote machine’s row to connect from that host. Paste your connection string or use Advanced to enter the host, database and authentication details. Choose Test Connection before saving.",
      ],
      [
        "Run a query",
        "Open a query against your database. Select the statement you want to execute, then press Ctrl+Enter or F5. With no selection, the entire query runs.",
        "SELECT CURRENT_TIMESTAMP AS observed_at;",
      ],
      [
        "Explore the results",
        "Shift+click selects a range and Ctrl+click toggles a row. Ctrl+C copies the selection with tab-separated cells. Use the server row’s Edit command to change connection settings.",
      ],
      [
        "Try Orbit SQL",
        "The demo runs PostgreSQL in your browser. Change DESC to ASC and press Ctrl+Enter. Open public.night_log in Databases to see individual observations. Use Reset demo to restore the sample data.",
      ],
    ],
    demo: "sql",
  },
  {
    id: "mcp",
    title: "MCP integration",
    icon: Plug,
    summary:
      "Connect an external agent to the active IDE so it can inspect projects, builds and debugger state.",
    steps: [
      [
        "Find the local endpoint",
        "While the IDE is running, choose File → Copy MCP Server URL. Add that URL to a trusted MCP client using Streamable HTTP. The default local address is shown below.",
        "http://127.0.0.1:47811/mcp",
      ],
      [
        "Check what is open",
        "Ask the client to call list_projects and get_status. Use get_diagnostics for current language server errors and get_build_errors for the last compilation. MCP tools under Reference lists the rest.",
      ],
      [
        "Inspect a paused process",
        "After a breakpoint, use get_debug_state to inspect the current location, stack and variables. Agents in the built-in chat already have the IDE connection and default to their chat’s project.",
      ],
    ],
  },
];
export const reference: Topic[] = [
  {
    id: "mcp-tools",
    icon: Wrench,
    title: "MCP tools",
    summary:
      "Everything an agent can do in the IDE: build, debug, edit, search and more.",
  },
  {
    id: "shortcuts",
    icon: Keyboard,
    title: "Keyboard shortcuts",
    summary:
      "Find a command by name or by key. These shortcuts apply to the desktop IDE.",
  },
  {
    id: "help",
    icon: HelpCircle,
    title: "Troubleshooting",
    summary: "Common fixes for setup, missing tools and workspace issues.",
  },
];
export const topics = [...intro, ...guides, ...reference];
export const fixes = [
  [
    "Why is Run missing?",
    "Check the folder you opened. Open a .NET solution or a directory containing package.json, go.mod, go.work or Cargo.toml. For a repository with multiple packages, open the target package directly and select a startup entry.",
    "projects",
  ],
  [
    "Why does Go to Definition do nothing?",
    "Wait for the language server to finish setting up. From a new terminal, check that the SDK is installed and available on PATH. For Rust, check rustup and rust-analyzer. For JavaScript, check Node.js and npm.",
    "editor",
  ],
  [
    "Why isn’t my breakpoint hit?",
    "Use F5 instead of Ctrl+F5. Choose the correct startup target, set the breakpoint on executable code and trigger that code path. For a web API, send a request after starting the server.",
    "debugging",
  ],
  [
    "Where did my conversation go?",
    "Click the five dots in the title bar and search across open projects. Closed conversations can be found in thread history. Check the project and machine if you have multiple checkouts.",
    "agents",
  ],
  [
    "Why can’t the agent connect?",
    "Keep agent-chat-host next to code-code on the computer running the project. Verify that your selected agent is set up on that computer. For remote projects, check the host installation and SSH connection.",
    "remote",
  ],
  [
    "How do I restore a hidden panel?",
    "Use the status bar buttons or the View menu. Ctrl+Shift+E opens Explorer. Ctrl+` toggles the terminal. Ctrl+Shift+P searches commands by name.",
    "shortcuts",
  ],
];
