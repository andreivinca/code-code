# code-code documentation

code-code is a minimal, fast IDE for .NET solutions, written in Rust. It exists to do one
job well, the Visual Studio **F5 loop** (pick a startup, build, run, watch the output), while the
code itself is written by coding agents.

| Document | What it covers |
| --- | --- |
| [Business requirements](business-requirements.md) | Why the product exists, who it is for, scope, non-goals, requirements |
| [Technical requirements](technical-requirements.md) | Platforms, stack, performance, security and other constraints |
| [Architecture](architecture.md) | Modules, threading, data flow, persisted state |
| [User guide](user-guide.md) | Projects, editor, run toolbar, terminals, shortcuts |
| [MCP server](mcp.md) | Tool reference for coding agents and client setup |
| [Decisions](decisions.md) | Why things are the way they are (decision log) |
| [Roadmap](roadmap.md) | What is done, what is next, known issues |
| [Thread workspace remediation](thread-workspaces-remediation.md) | Current implementation handoff, workspace identity, routing, UI and regression tests |
| [Original thread workspace plan](thread-workspaces.md) | Initial design and acceptance matrix before the product changes in D-35 |
| [Mobile implementation plan](mobile.md) | Remote-only GPUI client for Android and iPhone, shared chat and milestones |
| [Development](development.md) | Building, testing, conventions, pitfalls |

## Keeping these docs current

- Requirements have stable ids (`BR-…`, `TR-…`). Reference them in commits and issues, and
  never reuse an id; mark retired requirements as *Dropped* instead.
- When a change alters behavior, update the user guide or MCP reference in the same commit.
- Record any non-obvious technical choice in [decisions.md](decisions.md).
