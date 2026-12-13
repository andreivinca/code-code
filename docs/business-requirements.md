# Business requirements

## Problem

Visual Studio is heavy: slow to start, memory hungry and full of tools that go unused when the
code is written by coding agents. What remains essential in that workflow is small:

1. Open a large .NET solution (100+ projects) quickly.
2. Choose what to start (a multi-project launch profile or one project) and press **F5**.
3. See the build errors and each app's console output.
4. Glance at or lightly edit files, and find them in a solution tree.
5. Switch between several solutions or git worktrees without losing what is running.

code-code covers that loop and leaves everything else to the agents and their tools.

## Users

- **Primary:** a .NET developer who directs coding agents (such as deltadb, Claude Code or Zed
  agents) and needs to build, run and verify their changes.
- **Secondary:** the coding agents themselves, driving the IDE through MCP.

## Goals

- Start and stay fast and light, even with large solutions.
- Make the F5 loop identical in behavior to Visual Studio's for the same solution files
  (`.sln`, `.slnx`, `.slnLaunch`, `launchSettings.json`).
- Keep the UI minimal and familiar (Visual Studio dark look and key bindings).
- Let agents do everything the developer can do in the F5 loop.

## Non-goals

- A full Visual Studio replacement (designers, profilers, NuGet UI, refactoring tools).
- Writing code with AI inside the IDE; agents run outside and connect over MCP.
- A plugin or extension system.

## Requirements

Status: **Done**, **Partial**, **Planned**.

### Solutions and projects

| Id | Requirement | Status |
| --- | --- | --- |
| BR-01 | Open `.sln`, `.slnx` and single project files as .NET projects. | Done |
| BR-06 | Open any folder as a project of its own kind: its files, git (branches, changes, diffs), search and terminals, without .NET build, run or code intelligence. More project kinds will follow. | Done |
| BR-07 | Install the tools .NET projects need (debugger, C# language server) in the background once a .NET solution is listed, so they are ready when first used. | Done |
| BR-02 | Keep several solutions open as *projects* in a left-side panel; each has its own open files, terminals, running apps, explorer state and run settings, and keeps running while another is shown. | Done |
| BR-03 | Tell projects apart by name and git branch (git worktrees of one solution included). | Done |
| BR-04 | Restore the open projects, the active project and, per project, the open files, configuration and startup selection on the next start. | Done |
| BR-05 | Projects load only when first selected, so restoring many projects stays fast. | Done |

### Solution Explorer

| Id | Requirement | Status |
| --- | --- | --- |
| BR-10 | Show solution folders, projects and files like Visual Studio, with VS-style file nesting (`appsettings.X.json`, `.razor.cs`). | Done |
| BR-11 | Hide build output and tool folders (`bin`, `obj`, `node_modules`, `.vs`, `.git`, `.angular`, `TestResults`). | Done |
| BR-12 | Show startup projects in bold; offer project actions (set as startup, build, edit project file). | Done |
| BR-13 | Reflect files created, deleted or renamed by other tools without a manual refresh. | Done |
| BR-14 | Select the active document in the tree (Sync with Active Document). | Done |
| BR-15 | Rename files and folders in place, add files and folders, copy a file and paste it into a folder, drag files and folders into other folders, delete them. | Done |

### Editor

| Id | Requirement | Status |
| --- | --- | --- |
| BR-20 | Open files in tabs with syntax highlighting for C#, Razor/HTML, CSS, JS/TS, JSON, YAML, Markdown, XML project files. | Done |
| BR-21 | Preserve each file's encoding marker (BOM) and line endings when saving. | Done |
| BR-22 | Reload open files changed on disk by agents, unless they have unsaved edits. | Done |
| BR-23 | Never lose unsaved edits silently: ask on closing a tab, a project or the window. | Done |
| BR-24 | Code intelligence from Roslyn: go to definition (F12, Ctrl+click), find references (Shift+F12), go to implementation (Ctrl+F12), hover, completion, live diagnostics. | Partial (go to definition, find references; for agents also a file's outline, hover, the project's symbols and live diagnostics) |

### Build and run (the F5 loop)

| Id | Requirement | Status |
| --- | --- | --- |
| BR-30 | Choose the configuration (Debug/Release…) and the startup: a `.slnLaunch` profile or a single startable project; choose each project's launch profile (http/https…). | Done |
| BR-31 | F5 builds the startup projects once (in parallel), then starts each in its own terminal tab with its launch profile. | Done |
| BR-32 | Open the browser for web projects whose launch profile asks for it, once the app accepts connections. | Done |
| BR-33 | Stop (Shift+F5) ends the build and every started process tree; Restart (Ctrl+Shift+F5). | Done |
| BR-34 | Show build errors and warnings, and jump to an error's file and line from the build output. | Done (double-click a line) |
| BR-35 | An error list panel. | Planned |
| BR-36 | Debugging (breakpoints, stepping). | Done (netcoredbg: line breakpoints, stepping, Break All, call stack, locals, watches, unhandled exceptions; no conditions or hover values yet) |

### Terminals

| Id | Requirement | Status |
| --- | --- | --- |
| BR-40 | A terminal panel with tabs: shells opened with **+** in the solution folder, plus Build and app tabs from F5. | Done |
| BR-41 | Full colors, scrollback, paste. | Done |
| BR-42 | Select and copy terminal text with the mouse. | Done |

### Agents (MCP)

| Id | Requirement | Status |
| --- | --- | --- |
| BR-50 | Agents can list projects, read status, build and get structured errors, start/stop/restart, read terminal output, change the startup and configuration, open files, and create, rename, move, copy and delete files and folders. | Done |
| BR-51 | Agents can target any open project (by name, branch or path), not just the one shown. | Done |
| BR-52 | Agents can use code intelligence (definitions, references, live diagnostics) through MCP. | Done |
| BR-53 | Agents can debug: set breakpoints, start under the debugger, wait for a stop, read the call stack and locals, step, continue, pause, evaluate expressions and watch them. | Done |

### Look and feel

| Id | Requirement | Status |
| --- | --- | --- |
| BR-60 | Visual Studio dark theme and key bindings; a minimal title bar holding the menu (☰), document tabs and run toolbar. | Done |
| BR-61 | Status bar colored by state: purple when idle, orange while building or running. | Done |

## Success criteria

- A 100-project solution opens to a usable tree and editor in a few seconds.
- F5 on a multi-project launch profile behaves like Visual Studio's for the same files.
- An agent can complete "change, build, fix errors, run, check the logs" through MCP alone.
- The app stays responsive while apps run and stream output.
